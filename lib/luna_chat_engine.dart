part of 'main.dart';

typedef LunaChatCompletion = Future<ChatReplyResultDto?> Function({
  required List<ChatTurnInput> messages,
  required String conversationId,
  required int retainedStart,
  required String cardId,
  required int? requestId,
  required ChatInteractionContextDto interactionContext,
  ChatTimeContextDto? timeContext,
  String? systemPromptOverride,
});

class _LunaReplyTurn {
  _LunaReplyTurn(
    this.conversationId,
    this.id, {
    required this.useLiveApi,
    this.followup,
  });

  final String conversationId;
  final String id;
  final bool useLiveApi;
  final ShortFollowupDto? followup;
  int? followupDelay;
  bool readingStarted = false;
  String? checkinDelivery;
  bool sustain = false;
  String? systemPromptOverride;
  // Short followups have no user bubble to own a durable pending reply.
  // Keep their draft here until each bubble is actually delivered.
  List<LunaChatMessage> pendingBubbles = const [];
  String? inboxEventId;
  bool stopAfterBubble = false;
  int? responseStatus;
  int? responseLatencyMs;
  String? detachedJobId;
  bool stagedFromInbox = false;
  bool completedDirectlyFromInbox = false;
  LunaEvent? detachedErrorEvent;
}

class _LunaReplyFailure implements Exception {
  const _LunaReplyFailure(this.event);

  final LunaEvent event;
}

/// Centralized single-conversation-per-character chat engine hosting message
/// history, legacy multi-conversation consolidation, typing rhythm, merge-send,
/// media caching, composer drafts, and SQLite memory maintenance.
class LunaChatEngine extends ChangeNotifier {
  LunaChatEngine({
    this.chatCompletion,
    this.onToast,
    int Function()? monotonicMs,
  }) : _nowMs = monotonicMs ?? _monotonicClock() {
    _historyReady = _hydratePersistedChatHistory();
    LunaRustBridge.syncHistoryBeforeMemoryRefresh = _memoryRefreshSync;
    LunaRoleChatActions.clearRoleChat = clearRoleChat;
    LunaRoleChatActions.deleteRoleChat = deleteRoleChat;
  }

  static int Function() _monotonicClock() {
    final watch = Stopwatch()..start();
    return () => watch.elapsedMilliseconds;
  }

  final int Function() _nowMs;
  Timer? _followupTimer;
  void Function()? _resumeFollowup;
  int? _followupStarted;
  int _followupRounds = 0;
  bool _followupSustain = false;
  String? _followupAnchor;
  int? _editingUntil;
  int? _earliestBubble;
  bool _waitingForFollowupGap = false;
  bool _foreground = true;

  static const int _encodedPhotoCacheBudget = 8 * 1024 * 1024;
  static const int _reactionLeadMs = 240;
  static const _interjectionContext =
      '本轮有用户消息是在你先前的回复投递中途发出的。历史按回复轮次排列，那轮的剩余消息现已全部发出。'
      '若插话里是请你把上一轮说完，按已完成处理。有新内容就接着回应。用户明确要求再说一遍、引用或更正时，照实际要求回应。';
  static const _mergeSendDelay = Duration(milliseconds: 2200);
  static const _mergeTypingDelay = Duration(milliseconds: 1500);
  static const _mergeSendLimit = Duration(milliseconds: 6500);
  static final RegExp _gifIntentRegex = RegExp(
    r'(动图|动态图|表情包动图|\bgif\b|animated\s+gif)',
    caseSensitive: false,
  );

  final LunaChatCompletion? chatCompletion;
  final void Function(String message, {bool isError})? onToast;

  final List<LunaConversationSummary> _conversations =
      <LunaConversationSummary>[];
  final Map<String, List<LunaChatMessage>> _messagesByConversation =
      <String, List<LunaChatMessage>>{};
  final LunaComposerDrafts _composerDrafts = LunaComposerDrafts();
  final Map<String, bool> _queuedMaintenance = {};
  final Set<String> _maintaining = {};
  final _memoryIndexing = <String, Future<List<LunaChatMessage>?>>{};
  final Map<String, Timer> _reflectionTimers = {};
  int _composerPickToken = 0;
  final Map<String, int> _composerPickTokenByScope = <String, int>{};
  final _encodedPhotoCache = <(String, int), List<LunaEncodedPhoto>>{};
  final _interactionRandom = math.Random();
  final List<_LunaReplyTurn> _replyQueue = [];
  final Map<String, Completer<void>> _detachedJobCompleters =
      <String, Completer<void>>{};
  final Map<String, Set<String>> _runningDetachedJobIdsByCard =
      <String, Set<String>>{};
  final List<String> _mergedInboxEventIds = <String>[];
  Future<void>? _inboxSyncInFlight;
  bool _inboxSyncQueued = false;
  bool _inboxSyncQueuedFromBackground = false;
  final ValueNotifier<LunaTopPillStatus> topPillStatus =
      ValueNotifier<LunaTopPillStatus>(LunaTopPillStatus.idle);

  late final Future<void> Function(String) _memoryRefreshSync =
      _syncHistoryForMemoryRefresh;
  late final LunaTypingRhythm _typingRhythm = LunaTypingRhythm(
    _setAiTyping,
    nowMs: _nowMs,
  );
  late final Future<void> _historyReady;

  Future<void>? _memoryReconciliation;
  int _encodedPhotoCacheBytes = 0;
  bool _historyHydrated = false;
  bool _historyLoadFailed = false;
  bool _restoredFeed = false;
  bool _chatPaused = false;
  bool _disposed = false;

  String? _activeCardId;
  String? _activeConversationId;
  // The reply session can outlive its chat route while the list is visible.
  String? _openCardId;
  String? _conversationEntryMessageId;
  int _conversationSeq = 0;
  int _messageSeq = 0;
  int _replySeq = 0;
  int _replyGen = 0;
  int? _replyRequest;
  _LunaReplyTurn? _activeReplyTurn;
  _LunaReplyTurn? _mergingReplyTurn;
  Timer? _mergeSendTimer;
  Timer? _mergeTypingTimer;
  Timer? _mergeLimitTimer;
  Timer? _segmentTimer;
  Completer<void>? _segmentDeliveryCompleter;
  LunaChatMessage? _recallPreview;
  ({String messageId, String emoji})? _reactionPreview;
  List<LunaChatMessage>? _quoteIndexedMessages;
  Map<String, LunaChatMessage> _quoteSources = const {};
  ({
    List<LunaChatMessage> source,
    LunaChatMessage? recall,
    ({String messageId, String emoji})? reaction,
    List<LunaChatMessage> visible,
  })?
  _feedProjection;

  bool get historyHydrated => _historyHydrated;
  bool get historyLoadFailed => _historyLoadFailed;
  bool get restoredFeed => _restoredFeed;
  String? get activeCardId => _activeCardId;
  String? get activeConversationId => _activeConversationId;
  String? get openCardId => _openCardId;
  String? get conversationEntryMessageId => _conversationEntryMessageId;
  LunaChatMessage? get recallPreview => _recallPreview;

  Future<void> waitForHistoryReady() => _historyReady;
  LunaComposerDrafts get composerDrafts => _composerDrafts;
  List<LunaConversationSummary> get conversations =>
      List<LunaConversationSummary>.unmodifiable(_conversations);
  Map<String, List<LunaChatMessage>> get messagesByConversation =>
      Map<String, List<LunaChatMessage>>.unmodifiable(_messagesByConversation);

  void _emit() {
    if (!_disposed) notifyListeners();
  }

  void _setAiTyping(bool typing) {
    if (!_disposed) {
      topPillStatus.value = typing
          ? LunaTopPillStatus.typing
          : LunaTopPillStatus.idle;
    }
  }

  void handleMemoryPressure() {
    _encodedPhotoCache.clear();
    _encodedPhotoCacheBytes = 0;
  }

  void handleLifecycleState(AppLifecycleState state) {
    _foreground = state == AppLifecycleState.resumed;
    if (!_foreground) _invalidateFollowupView();
    if (state == AppLifecycleState.hidden ||
        state == AppLifecycleState.paused ||
        state == AppLifecycleState.detached) {
      unawaited(_composerDrafts.flush());
    }
    if (state == AppLifecycleState.resumed) {
      _chatPaused = false;
      if (_openCardId case final String openCardId) {
        unawaited(LunaBackgroundBridge.setActiveForegroundRole(openCardId));
      }
      unawaited(_syncOnResume());
    } else if (state == AppLifecycleState.paused ||
        state == AppLifecycleState.detached) {
      if (_mergingReplyTurn != null &&
          LunaBackgroundBridge.isDetachedExecutionAvailable) {
        _finishMergeWindow();
      }
      _chatPaused = true;
      unawaited(LunaBackgroundBridge.setActiveForegroundRole(null));
      final bool activeIsDetached = _activeReplyTurn?.detachedJobId != null;
      if (state == AppLifecycleState.detached &&
          !activeIsDetached &&
          _cancelPendingReply()) {
        _emit();
        _persistChatHistory();
      } else if (_historyHydrated && !_historyLoadFailed) {
        _runDetached(LunaChatStorage.flushPending(), LunaEvent.storageFailed);
      }
    }
  }

  Future<void> _syncOnResume() async {
    await _historyReady;
    if (_disposed) return;
    await _syncBackgroundInboxInternal(fromBackground: true);
    if (!_disposed && !_chatPaused) {
      _drainReplyQueue();
    }
  }

  Future<void> syncBackgroundInbox() async {
    await _historyReady;
    if (_disposed || _historyLoadFailed) return;
    await _syncBackgroundInboxInternal(fromBackground: _chatPaused);
  }

  void handleNativeDetachedJobUpdated(LunaNativeDetachedJob job) {
    if (_disposed) return;
    if (job.cardId case final cardId? when cardId.isNotEmpty) {
      if (job.isRunning) {
        (_runningDetachedJobIdsByCard[cardId] ??= <String>{}).add(job.jobId);
      } else {
        _runningDetachedJobIdsByCard[cardId]?.remove(job.jobId);
        if (_runningDetachedJobIdsByCard[cardId]?.isEmpty == true) {
          _runningDetachedJobIdsByCard.remove(cardId);
        }
      }
    }
    unawaited(syncBackgroundInbox());
  }

  LunaConversationSummary? conversationForCard(String cardId) {
    final String defaultId = LunaRustBridge.defaultCharacterCardId;
    for (final conv in _conversations) {
      if (conv.characterCardIdOr(defaultId) == cardId) return conv;
    }
    return null;
  }

  String composerScopeForCard(String cardId) {
    final conv = conversationForCard(cardId);
    return conv != null
        ? LunaComposerDrafts.chatScope(conv.id)
        : LunaComposerDrafts.roleScope(cardId);
  }

  String? draftPreviewForCard(String cardId) {
    final String scope = composerScopeForCard(cardId);
    final LunaComposerDraft? draft = _composerDrafts[scope];
    if (draft == null) return null;
    if (draft.text.trim().isNotEmpty) return draft.text;
    if (draft.photos.isNotEmpty) return '[图片]';
    return null;
  }

  LunaConversationSummary? _conversation(String? id) {
    if (id == null) return null;
    for (final conv in _conversations) {
      if (conv.id == id) return conv;
    }
    return null;
  }

  rust_proactive.LiveCharacterStateDto? _liveState;
  int _liveStateRead = 0;

  LunaAttention _attentionFor(String cardId, Duration? gap) {
    final state = _liveState?.cardId == cardId ? _liveState : null;
    return LunaAttention.fromState(
      state?.activity ?? '',
      state?.mood ?? '',
      gap,
    );
  }

  Future<void> _refreshLiveState(String cardId) async {
    if (!LunaRustBridge.hasMemoryStorage || _openCardId != cardId) return;
    final read = ++_liveStateRead;
    final now = DateTime.now();
    try {
      final state = await rust_proactive.loadLiveCharacterState(
        cardId: cardId,
        nowMs: now.millisecondsSinceEpoch,
        localOffsetMinutes: now.timeZoneOffset.inMinutes,
      );
      if (!_disposed && _openCardId == cardId && read == _liveStateRead) {
        _liveState = state?.localDate == now.toIso8601String().substring(0, 10)
            ? state
            : null;
      }
    } catch (_) {
      // A role can still chat while its local timeline is unavailable.
      if (read == _liveStateRead) _liveState = null;
    }
  }

  Future<void> enterRoleChat(String cardId) async {
    if (_disposed) return;
    if (_openCardId != cardId) _invalidateFollowupView();
    _openCardId = cardId;
    if (!_historyHydrated) {
      await _historyReady;
    }
    if (_disposed || _historyLoadFailed || _openCardId != cardId) return;
    unawaited(_refreshLiveState(cardId));
    final String? previousConvId = _activeConversationId;
    final String? nextConvId = conversationForCard(cardId)?.id;
    bool historyChanged = false;
    if (_activeCardId != cardId) {
      if (_activeReplyTurn?.detachedJobId != null) {
        // Keep Android shortService running for the previous role; only detach
        // the foreground UI watcher and reset local typing state.
        final previousJobId = _activeReplyTurn!.detachedJobId!;
        final wasStaged =
            _activeReplyTurn!.followup != null &&
            _activeReplyTurn!.stagedFromInbox;
        _replyRequest = null;
        _replyGen++;
        _activeReplyTurn = null;
        _typingRhythm.stop(keepVisible: false);
        _signalDetachedResult(previousJobId);
        _detachedJobCompleters.remove(previousJobId);
        if (wasStaged) unawaited(syncBackgroundInbox());
      } else {
        historyChanged = _cancelPendingReply();
      }
      if (previousConvId != null && previousConvId != nextConvId) {
        _scheduleMaintenance(previousConvId, flushTail: true);
      }
    }
    _activeCardId = cardId;
    _activeConversationId = nextConvId;
    _conversationEntryMessageId = null;
    if (LunaRustBridge.activeCharacterCard.id != cardId &&
        LunaRustBridge.characterCard(cardId) != null) {
      unawaited(LunaRustBridge.selectCharacterCard(cardId));
    }
    if (nextConvId != null) {
      historyChanged = _setUnread(nextConvId, false) || historyChanged;
      _scheduleMaintenance(nextConvId);
    }
    if (!_chatPaused) {
      unawaited(LunaBackgroundBridge.setActiveForegroundRole(cardId));
    }
    _refreshTopPillForCurrentRole();
    _emit();
    if (historyChanged) unawaited(_persistChatHistory());
  }

  void leaveRoleChat(String cardId, {bool fromDispose = false}) {
    if (_disposed || _openCardId != cardId) return;
    _invalidateFollowupView();
    _openCardId = null;
    unawaited(LunaBackgroundBridge.setActiveForegroundRole(null));
    unawaited(_composerDrafts.flush());
    final String? previousConvId = _activeConversationId;
    _conversationEntryMessageId = null;
    if (previousConvId != null) {
      _scheduleMaintenance(previousConvId, flushTail: true);
    }
    if (fromDispose) {
      scheduleMicrotask(_emit);
    } else {
      _emit();
    }
  }

  bool _setUnread(String conversationId, bool hasUnread) {
    final index = _conversations.indexWhere(
      (conv) => conv.id == conversationId,
    );
    if (index < 0 || _conversations[index].hasUnread == hasUnread) return false;
    _conversations[index] = _conversations[index].copyWith(
      hasUnread: hasUnread,
    );
    return true;
  }

  Future<void> attachComposerPhoto(String scope) async {
    if (_disposed || !_historyHydrated || _historyLoadFailed) return;
    final int token = ++_composerPickToken;
    _composerPickTokenByScope[scope] = token;
    try {
      final picked = await LunaPhotoPicker.pickPhoto();
      if (_disposed ||
          picked == null ||
          _composerPickTokenByScope[scope] != token) {
        return;
      }
      final staged = await _composerDrafts.stagePhoto(picked);
      if (_disposed || _composerPickTokenByScope[scope] != token) {
        await _composerDrafts.discardStagedPhoto(staged);
        return;
      }
      final draft = _composerDrafts[scope];
      _composerDrafts.update(
        scope,
        text: draft?.text ?? '',
        quoteId: draft?.quoteId,
        photos: [...?draft?.photos, staged],
      );
      _emit();
      unawaited(_composerDrafts.flush());
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      if (!_disposed && _composerPickTokenByScope[scope] == token) {
        onToast?.call('暂时无法添加这张图片', isError: true);
      }
    } finally {
      if (_composerPickTokenByScope[scope] == token) {
        _composerPickTokenByScope.remove(scope);
      }
    }
  }

  void cancelComposerPhotoPick(String scope) {
    _composerPickTokenByScope.remove(scope);
  }

  Future<void> togglePinRole(String cardId) async {
    if (!_historyHydrated) await _historyReady;
    if (_disposed || _historyLoadFailed) return;
    HapticFeedback.selectionClick();
    final existing = conversationForCard(cardId);
    if (existing != null) {
      final int idx = _conversations.indexOf(existing);
      _conversations[idx] = existing.copyWith(isPinned: !existing.isPinned);
    } else {
      final String id = 'chat_${++_conversationSeq}';
      _conversations.insert(
        0,
        LunaConversationSummary(
          id: id,
          title: LunaRustBridge.displayNameFor(cardId),
          characterCardId: cardId,
          isPinned: true,
        ),
      );
      _messagesByConversation[id] = const <LunaChatMessage>[];
    }
    _emit();
    _persistChatHistory();
  }

  Future<void> clearRoleChat(String cardId) async {
    await _historyReady;
    if (_disposed || _historyLoadFailed) return;
    final conv = conversationForCard(cardId);
    if (conv == null) {
      await _composerDrafts.forgetRole(cardId);
      _emit();
      return;
    }
    final String convId = conv.id;
    final List<LunaChatMessage> oldMessages =
        _messagesByConversation[convId] ?? const <LunaChatMessage>[];
    if (_activeConversationId == convId) {
      _endFollowupChain();
      _cancelPendingReply(retryable: false);
    }
    _queuedMaintenance.remove(convId);
    _evictCachedPhotos(oldMessages);

    if (conv.isPinned) {
      final int idx = _conversations.indexOf(conv);
      if (idx != -1) {
        _conversations[idx] = conv.copyWith(
          title: LunaRustBridge.displayNameFor(cardId),
          hasUnread: false,
        );
      }
      _messagesByConversation[convId] = const <LunaChatMessage>[];
    } else {
      _conversations.remove(conv);
      _messagesByConversation.remove(convId);
      if (_activeConversationId == convId) {
        _activeConversationId = null;
      }
    }
    _conversationEntryMessageId = null;
    _emit();

    final bool saved = await _persistChatHistory(discardBackup: true);
    if (saved) {
      await _composerDrafts.forgetConversation(convId);
      await _composerDrafts.forgetRole(cardId);
      try {
        await _memoryReconciliation;
        await LunaRustBridge.deleteMemoryHistory(convId, cardId);
      } catch (_) {
        LunaDiagnostics.record(LunaEvent.memoryFailed);
      }
      await LunaChatStorage.deleteConversationMedia(
        convId,
        deletedMessages: oldMessages,
      );
    }
    _emit();
  }

  Future<void> deleteRoleChat(String cardId) async {
    await _historyReady;
    if (_disposed || _historyLoadFailed) return;
    final conv = conversationForCard(cardId);
    final List<LunaChatMessage> oldMessages = conv == null
        ? const <LunaChatMessage>[]
        : (_messagesByConversation[conv.id] ?? const <LunaChatMessage>[]);
    if (conv != null) {
      if (_activeConversationId == conv.id) {
        _cancelPendingReply(retryable: false);
        _activeConversationId = null;
      }
      _queuedMaintenance.remove(conv.id);
      _conversations.remove(conv);
      _messagesByConversation.remove(conv.id);
    }
    if (_activeCardId == cardId) {
      _activeCardId = null;
    }
    if (_openCardId == cardId) _openCardId = null;
    _evictCachedPhotos(oldMessages);
    _emit();

    final bool saved = await _persistChatHistory(discardBackup: true);
    if (saved) {
      if (conv != null) {
        await _composerDrafts.forgetConversation(conv.id);
        await LunaChatStorage.deleteConversationMedia(
          conv.id,
          deletedMessages: oldMessages,
        );
      }
      await _composerDrafts.forgetRole(cardId);
    }
  }

  void _evictCachedPhotos(List<LunaChatMessage> messages) {
    for (final LunaChatMessage message in messages) {
      for (final LunaPickedPhoto photo in message.photos) {
        for (final key
            in _encodedPhotoCache.keys
                .where((key) => key.$1 == photo.path)
                .toList()) {
          _removeCachedPhoto(key);
        }
      }
    }
  }

  LunaChatHistorySnapshot _captureHistorySnapshot() {
    return LunaChatHistorySnapshot(
      conversations: List<LunaConversationSummary>.unmodifiable(_conversations),
      messagesByConversation: Map<String, List<LunaChatMessage>>.unmodifiable(
        _messagesByConversation,
      ),
      activeConversationId: _activeConversationId,
      conversationSeq: _conversationSeq,
      messageSeq: _messageSeq,
      sentComposerDrafts: _composerDrafts.sentRevisions,
    );
  }

  Future<bool> _persistChatHistory({bool discardBackup = false}) async {
    try {
      final saved = await LunaChatStorage.save(
        _captureHistorySnapshot(),
        discardBackup: discardBackup,
      );
      if (!saved && defaultTargetPlatform == TargetPlatform.android) {
        LunaDiagnostics.record(LunaEvent.storageFailed);
      }
      return saved;
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      return false;
    }
  }

  Future<void> _hydratePersistedChatHistory() async {
    final history = (
      LunaChatStorage.load(),
      !kIsWeb && Platform.isAndroid
          ? LunaRustBridge.ensureAppearanceReady()
          : Future<void>.value(),
    ).wait.then((result) => result.$1);
    LunaChatHistorySnapshot? snapshot;
    try {
      await _composerDrafts.restore(history);
      snapshot = await history;
      if (_disposed) return;
      if (snapshot != null && !snapshot.isEmpty) {
        final merged = LunaChatStorage.consolidateByCharacterCard(
          snapshot,
          defaultCardId: LunaRustBridge.defaultCharacterCardId,
        );
        if (merged.changed) {
          await _composerDrafts.commitConversationMerge(merged);
          unawaited(_composerDrafts.flush());
        }
        snapshot = merged.snapshot;
      }
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      if (_disposed) return;
      _historyLoadFailed = true;
      _historyHydrated = true;
      _emit();
      onToast?.call('聊天记录暂时无法读取，请重启后重试', isError: true);
      return;
    }
    if (_disposed) return;

    if (snapshot != null && !snapshot.isEmpty) {
      _restoredFeed = true;
      _conversations
        ..clear()
        ..addAll(snapshot.conversations);
      _messagesByConversation
        ..clear()
        ..addAll(snapshot.messagesByConversation);
      _conversationSeq = snapshot.conversationSeq;
      _messageSeq = snapshot.messageSeq;
      if (_activeCardId != null) {
        _activeConversationId = conversationForCard(_activeCardId!)?.id;
      }
    }
    if (Platform.isAndroid) {
      await LunaRustBridge.ensureInitialized();
      if (_disposed) return;
    }
    if (Platform.isAndroid || LunaRustBridge.hasBackgroundSyncSource) {
      await _syncBackgroundInboxInternal(fromBackground: true);
      if (_disposed) return;
      if (_conversations.isNotEmpty) {
        _restoredFeed = true;
        if (_activeCardId != null) {
          _activeConversationId = conversationForCard(_activeCardId!)?.id;
        }
      }
    }
    _historyHydrated = true;
    _refreshTopPillForCurrentRole();
    _emit();

    if (snapshot != null || _conversations.isNotEmpty) {
      final snap = _captureHistorySnapshot();
      _memoryReconciliation = _reconcileMemory(_conversations.toList());
      _runDetached(_backfillMemory(snap), LunaEvent.memoryFailed);
    }
  }

  void _stopActiveReply({bool keepTyping = false}) {
    _replyGen++;
    _waitingForFollowupGap = false;
    _activeReplyTurn = null;
    _typingRhythm.stop(keepVisible: keepTyping);
    LunaRustBridge.cancelRequest(_replyRequest);
    _replyRequest = null;
    _segmentTimer?.cancel();
    _segmentTimer = null;
    final delivery = _segmentDeliveryCompleter;
    _segmentDeliveryCompleter = null;
    if (delivery != null && !delivery.isCompleted) delivery.complete();
    _recallPreview = null;
    _reactionPreview = null;
  }

  void _clearMergeWindow() {
    _mergeSendTimer?.cancel();
    _mergeSendTimer = null;
    _mergeTypingTimer?.cancel();
    _mergeTypingTimer = null;
    _mergeLimitTimer?.cancel();
    _mergeLimitTimer = null;
    _mergingReplyTurn = null;
  }

  void _finishMergeWindow() {
    _clearMergeWindow();
    _drainReplyQueue();
  }

  void updateMergeTyping(String text) {
    _editingUntil = text.trim().isEmpty ? null : _nowMs() + 6000;
    _resumeFollowup?.call();
    if (_mergingReplyTurn == null) return;
    _mergeTypingTimer?.cancel();
    _mergeTypingTimer = null;
    if (text.trim().isNotEmpty) {
      _mergeTypingTimer = Timer(_mergeTypingDelay, () {
        _mergeTypingTimer = null;
        if (_mergeSendTimer == null) _finishMergeWindow();
      });
    } else if (_mergeSendTimer == null) {
      _finishMergeWindow();
    }
  }

  bool _cancelPendingReply({bool retryable = true, bool resetPill = true}) {
    final interrupted = _activeReplyTurn != null || _replyQueue.isNotEmpty;
    _clearMergeWindow();
    _replyQueue.clear();
    _stopActiveReply(keepTyping: !resetPill);
    final id = _activeConversationId;
    final messages = _messagesByConversation[id];
    if (!retryable || !interrupted || id == null || messages == null) {
      return false;
    }
    _messagesByConversation[id] = List.unmodifiable([
      for (final message in messages)
        if (message.replyState == LunaReplyState.pending)
          message.markReplyFailed()
        else
          message,
    ]);
    LunaDiagnostics.record(LunaEvent.chatInterrupted);
    return true;
  }

  LunaChatMessage? quoteSourceFor(String cardId, String? messageId) {
    if (messageId == null) {
      _quoteIndexedMessages = null;
      _quoteSources = const {};
      return null;
    }
    final String? convId = conversationForCard(cardId)?.id;
    final messages = convId == null ? null : _messagesByConversation[convId];
    if (!identical(messages, _quoteIndexedMessages)) {
      _quoteSources = {
        for (final message in (messages ?? const <LunaChatMessage>[]).reversed)
          if (!message.isRecalled && !message.replyDeferred)
            message.id: message,
      };
      _quoteIndexedMessages = messages;
    }
    return _quoteSources[messageId];
  }

  List<LunaChatMessage> visibleMessagesForCard(String cardId) {
    final String? convId = conversationForCard(cardId)?.id;
    final List<LunaChatMessage> messages =
        (convId == null ? null : _messagesByConversation[convId]) ??
        const <LunaChatMessage>[];
    final bool isActiveConv = convId != null && convId == _activeConversationId;
    final recall = isActiveConv ? _recallPreview : null;
    final reaction = isActiveConv ? _reactionPreview : null;
    final cached = _feedProjection;
    if (cached != null &&
        identical(cached.source, messages) &&
        identical(cached.recall, recall) &&
        cached.reaction == reaction) {
      return cached.visible;
    }

    List<LunaChatMessage>? visible;
    for (var i = 0; i < messages.length; i++) {
      final message = messages[i];
      final next = switch (message) {
        _ when message.replyDeferred => null,
        _ when recall?.id == message.id => recall,
        _ when reaction?.messageId == message.id => message.copyWith(
          reactionEmoji: reaction!.emoji,
        ),
        _ => message,
      };
      if (!identical(next, message)) visible ??= messages.sublist(0, i);
      if (next != null) visible?.add(next);
    }
    final result = visible ?? messages;
    _feedProjection = (
      source: messages,
      recall: recall,
      reaction: reaction,
      visible: result,
    );
    return result;
  }

  String? _validAiReplySource(String conversationId, String? sourceId) {
    if (sourceId == null) return null;
    final source = _messagesByConversation[conversationId]
        ?.where((message) => message.id == sourceId)
        .firstOrNull;
    return source != null && source.isUser && !source.isRecalled
        ? source.id
        : null;
  }

  bool _isCurrentReply(String conversationId, int gen) =>
      !_disposed && gen == _replyGen && _activeConversationId == conversationId;

  Future<bool> _waitForReplySegment(
    String conversationId,
    int gen,
    int ms,
  ) async {
    final pending = Completer<void>();
    _segmentDeliveryCompleter = pending;
    _segmentTimer = Timer(Duration(milliseconds: ms), pending.complete);
    await pending.future;
    if (identical(_segmentDeliveryCompleter, pending)) {
      _segmentDeliveryCompleter = null;
      _segmentTimer = null;
    }
    return _isCurrentReply(conversationId, gen);
  }

  void _previewReplyReaction(_LunaReplyTurn turn, String emoji) {
    final owner = _messagesByConversation[turn.conversationId]!.lastWhere(
      (message) => message.isUser && message.replyTurnId == turn.id,
    );
    _reactionPreview = (messageId: owner.id, emoji: emoji);
    _emit();
  }

  void _stageReply(
    _LunaReplyTurn turn,
    List<({String text, String? quoteId})> segments, {
    RecallDirectiveDto? recall,
    String? imageQuoteId,
    String? reactionEmoji,
    LunaPickedPhoto? photo,
    List<({String text, String? quoteId})> postImageSegments = const [],
  }) {
    LunaChatMessage stage({
      String text = '',
      LunaPickedPhoto? photo,
      String? replyTo,
      ({String text, int atMs})? recall,
    }) => LunaChatMessage(
      id: 'msg_${++_messageSeq}',
      sender: LunaMessageSender.ai,
      text: text,
      photos: photo == null ? const [] : [photo],
      replyToMessageId: replyTo,
      recall: recall,
      replyGroupId: turn.id,
      replyTurnId: turn.id,
      replyDeferred: true,
    );

    String? validQuote(String? id) =>
        _validAiReplySource(turn.conversationId, id);
    final staged = <LunaChatMessage>[
      for (final (index, segment) in segments.indexed) ...[
        if (recall != null && index == recall.precedingSegments)
          stage(recall: (text: recall.draft, atMs: 0)),
        stage(text: segment.text, replyTo: validQuote(segment.quoteId)),
      ],
      if (photo != null) stage(photo: photo, replyTo: validQuote(imageQuoteId)),
      for (final segment in postImageSegments)
        stage(text: segment.text, replyTo: validQuote(segment.quoteId)),
    ];
    final reaction = reactionEmoji?.trim() ?? '';
    if (staged.isEmpty && reaction.isEmpty) {
      throw const _LunaReplyFailure(LunaEvent.chatInvalidResponse);
    }
    if (turn.followup != null) {
      turn.pendingBubbles = staged;
      return;
    }
    final current = [..._messagesByConversation[turn.conversationId]!];
    final owner = current.lastIndexWhere(
      (message) => message.isUser && message.replyTurnId == turn.id,
    );
    if (reaction.isNotEmpty) {
      if (staged.isEmpty) {
        current[owner] = current[owner].copyWith(reactionEmoji: reaction);
      } else {
        staged[0] = staged[0].copyWith(reactionEmoji: reaction);
      }
    }
    current.insertAll(owner + 1, staged);
    _saveReplyMessages(turn.conversationId, current);
  }

  Future<bool> _saveReplyMessages(
    String conversationId,
    List<LunaChatMessage> messages,
  ) {
    _messagesByConversation[conversationId] = List.unmodifiable(messages);
    final cardId = _activeCardId;
    if (cardId != null && conversationId == _activeConversationId) {
      final scope = composerScopeForCard(cardId);
      final draft = _composerDrafts[scope];
      if (draft?.quoteId != null &&
          quoteSourceFor(cardId, draft?.quoteId) == null) {
        _composerDrafts.update(
          scope,
          text: draft!.text,
          quoteId: null,
          photos: draft.photos,
        );
      }
    }
    _emit();
    return _persistChatHistory();
  }

  Future<void> _deliverReplySegments({
    required _LunaReplyTurn turn,
    required int gen,
  }) async {
    final conversationId = turn.conversationId;
    final staged = turn.followup != null
        ? turn.pendingBubbles
        : _messagesByConversation[conversationId]!
              .where(
                (message) => !message.isUser && message.replyTurnId == turn.id,
              )
              .toList(growable: false);
    final start = staged.indexWhere((message) => message.replyDeferred);
    if (start < 0) return;
    if (staged[start].reactionEmoji case final emoji?
        when _reactionPreview == null) {
      _previewReplyReaction(turn, emoji);
      if (!await _waitForReplySegment(conversationId, gen, _reactionLeadMs)) {
        return;
      }
    }
    for (int i = start; i < staged.length; i++) {
      final message = staged[i];
      final draft = message.recall;
      final text = draft?.text ?? message.text;
      if (text.isNotEmpty) {
        final characters = text.characters.length;
        await _typingRhythm.waitForBubble(
          characters: characters,
          reuseWaiting: i == 0,
        );
        if (!_isCurrentReply(conversationId, gen)) return;
      }
      if (i == start && turn.followup != null && _earliestBubble != null) {
        final wait = _earliestBubble! - _nowMs();
        _waitingForFollowupGap = wait > 0;
        if (wait > 0 &&
            !await _waitForReplySegment(conversationId, gen, wait)) {
          return;
        }
      }
      _waitingForFollowupGap = false;
      _typingRhythm.bubbleDelivered();
      final sentAt = DateTime.now();
      final sentAtMs = sentAt.millisecondsSinceEpoch;
      final current = [..._messagesByConversation[conversationId]!];
      var index = current.indexWhere((entry) => entry.id == message.id);
      if (turn.followup != null && index < 0) {
        // Keep an already composed bubble with its turn if the user interjects.
        index = current.indexWhere(
          (m) => m.interjectedDuringReplyId == turn.id,
        );
        if (index < 0) index = current.length;
        current.insert(index, message);
      }
      if (message.reactionEmoji case final reaction?) {
        final owner = current.lastIndexWhere(
          (entry) => entry.isUser && entry.replyTurnId == turn.id,
        );
        current[owner] = current[owner].copyWith(reactionEmoji: reaction);
        _reactionPreview = null;
      }
      final delivered = message.copyWith(
        sentAtMs: sentAtMs,
        sentAtOffsetMinutes: sentAt.timeZoneOffset.inMinutes,
        replyDeferred: false,
        clearReaction: true,
      );
      if (_openCardId == null) _setUnread(conversationId, true);
      if (draft == null) {
        current[index] = delivered;
        final saved = _saveReplyMessages(conversationId, current);
        if (turn.checkinDelivery == delivered.text) {
          final card = _conversation(conversationId)?.characterCardId;
          if (card != null) {
            _runDetached(
              saved.then((committed) async {
                if (committed) {
                  await rust_proactive.confirmEventCheckin(
                    cardId: card,
                    text: delivered.text,
                    sentAtMs: sentAtMs,
                  );
                }
              }),
              LunaEvent.memoryFailed,
            );
          }
          turn.checkinDelivery = null;
        }
        if (turn.stopAfterBubble) return;
        continue;
      }

      final holdMs =
          1300 +
          math.min<int>(900, draft.text.characters.length * 18) +
          _interactionRandom.nextInt(401);
      current[index] = delivered.copyWith(
        recall: (text: draft.text, atMs: sentAtMs + holdMs),
      );
      _recallPreview = LunaChatMessage(
        id: message.id,
        sender: LunaMessageSender.ai,
        text: draft.text,
        sentAtMs: sentAtMs,
        replyGroupId: message.replyGroupId,
      );
      _saveReplyMessages(conversationId, current);
      if (!await _waitForReplySegment(conversationId, gen, holdMs)) return;
      _recallPreview = null;
      _emit();
      final quietMs = 800 + _interactionRandom.nextInt(801);
      if (!await _waitForReplySegment(conversationId, gen, quietMs)) return;
    }
  }

  ChatInteractionContextDto _replyInteractionContext(
    List<LunaChatMessage> history,
    _LunaReplyTurn turn,
  ) {
    int? lastRecall;
    int turnsSinceRecall = 0;
    int currentBubbles = 0;
    String? currentMessageId;
    bool currentHasPhotos = false;
    int consecutiveReactions = 0;
    bool countReactions = true;
    bool inUserTurn = false;
    String? previousGroup;
    for (final message in history.reversed) {
      if (!message.isUser) {
        lastRecall ??= message.recall?.atMs;
        inUserTurn = false;
        continue;
      }
      final isCurrent = message.replyTurnId == turn.id;
      if (isCurrent) {
        currentBubbles++;
        currentMessageId = message.id;
        currentHasPhotos |= message.hasPhotos;
      }
      final group = message.replyTurnId ?? message.replyGroupId;
      if (inUserTurn &&
          group == previousGroup &&
          (group != null || !message.hasReaction)) {
        continue;
      }
      inUserTurn = true;
      previousGroup = group;
      if (lastRecall == null) turnsSinceRecall++;
      if (!isCurrent && countReactions) {
        if (message.hasReaction) consecutiveReactions++;
        countReactions = message.hasReaction && consecutiveReactions < 2;
      }
      if (lastRecall != null && !countReactions) break;
    }
    return ChatInteractionContextDto(
      shortFollowup: turn.followup,
      singleUserMessageId: currentBubbles == 1 ? currentMessageId : null,
      consecutiveReactions: consecutiveReactions,
      lastRecallAtMs: lastRecall,
      userTurnsSinceRecall: currentHasPhotos ? null : turnsSinceRecall,
    );
  }

  Set<String> _supersedeUnshownReply(
    String conversationId,
    List<LunaChatMessage> history,
  ) {
    final active = _activeReplyTurn;
    if (active == null || active.conversationId != conversationId) {
      return const <String>{};
    }
    final shownTurns = {
      for (final message in history)
        if (!message.isUser && !message.replyDeferred) ?message.replyTurnId,
    };
    if (active.followup != null &&
        (_typingRhythm.bubbleImminent || _waitingForFollowupGap) &&
        (_earliestBubble ?? 0) - _nowMs() < 1500) {
      active.stopAfterBubble = true;
      return const <String>{};
    }
    if (active.followup == null && shownTurns.contains(active.id)) {
      return const <String>{};
    }
    if (active.detachedJobId case final job? when active.followup != null) {
      final waiter = _detachedJobCompleters.remove(job);
      if (waiter != null && !waiter.isCompleted) waiter.complete();
    }

    final replaced = {active.id};
    _replyQueue.removeWhere((turn) {
      if (turn.conversationId != conversationId ||
          shownTurns.contains(turn.id)) {
        return false;
      }
      replaced.add(turn.id);
      return true;
    });
    if (replaced.contains(_mergingReplyTurn?.id)) _clearMergeWindow();
    _stopActiveReply(keepTyping: true);
    return replaced;
  }

  void _enqueueReply(
    _LunaReplyTurn turn, {
    bool mergeSends = false,
    bool replacesActive = false,
  }) {
    if (!identical(_mergingReplyTurn, turn)) {
      _replyQueue.insert(replacesActive ? 0 : _replyQueue.length, turn);
      if (mergeSends) {
        _clearMergeWindow();
        _mergingReplyTurn = turn;
        _mergeLimitTimer = Timer(_mergeSendLimit, _finishMergeWindow);
      }
    }
    if (mergeSends) {
      _mergeSendTimer?.cancel();
      _mergeTypingTimer?.cancel();
      _mergeTypingTimer = null;
      _mergeSendTimer = Timer(_mergeSendDelay, () {
        _mergeSendTimer = null;
        if (_mergeTypingTimer == null) _finishMergeWindow();
      });
    }
    _drainReplyQueue();
  }

  void _drainReplyQueue() {
    if (_chatPaused ||
        _activeReplyTurn != null ||
        _replyQueue.isEmpty ||
        identical(_replyQueue.first, _mergingReplyTurn)) {
      return;
    }
    final turn = _activeReplyTurn = _replyQueue.removeAt(0);
    unawaited(_runReply(turn, ++_replyGen));
  }

  void retryReply(String cardId, String messageId) {
    final String? conversationId = conversationForCard(cardId)?.id;
    if (conversationId == null ||
        _activeConversationId != conversationId ||
        _chatPaused) {
      return;
    }
    final current = _messagesByConversation[conversationId]!;
    final target = current
        .where((message) => message.id == messageId)
        .firstOrNull;
    final turnId = target?.failedReplyGroupId;
    if (turnId == null) return;
    _endFollowupChain();
    _saveReplyMessages(conversationId, [
      for (final message in current)
        if (message.failedReplyGroupId == turnId)
          message.copyWith(
            replyState: LunaReplyState.pending,
            replyTurnId: turnId,
          )
        else
          message,
    ]);
    _enqueueReply(_LunaReplyTurn(conversationId, turnId, useLiveApi: true));
  }

  static String? _messageTime(LunaChatMessage? message) {
    final sentAtMs = message?.sentAtMs;
    if (sentAtMs == null) return null;
    final sentAt = DateTime.fromMillisecondsSinceEpoch(sentAtMs);
    if (sentAt.year > 9999) return null;
    return LunaRustBridge.formatDeviceLocalTime(
      sentAt,
      recordedOffsetMinutes: message?.sentAtOffsetMinutes,
      includeFractionalSeconds: true,
    );
  }

  Future<void> _runReply(_LunaReplyTurn turn, int gen) async {
    final conversationId = turn.conversationId;
    LunaEvent? failure;
    try {
      final cardId = _conversation(conversationId)?.characterCardId;
      final history = _messagesByConversation[conversationId]!;
      final isStaged = history.any(
        (message) => !message.isUser && message.replyTurnId == turn.id,
      );
      if (!isStaged) {
        final owner = history.lastIndexWhere(
          (message) => message.isUser && message.replyTurnId == turn.id,
        );
        if (turn.useLiveApi) {
          final card = cardId == null
              ? null
              : LunaRustBridge.characterCard(cardId);
          if (card == null) {
            throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
          }
          final throughUser = turn.followup == null
              ? history.take(owner + 1)
              : history;
          final first = history.indexWhere(
            (message) => message.isUser && message.replyTurnId == turn.id,
          );
          final previous = first < 0
              ? null
              : history
                    .take(first)
                    .where((message) => !message.replyDeferred)
                    .lastOrNull;
          final timeContext = first < 0
              ? null
              : ChatTimeContextDto(
                  isFirstTurn: previous == null,
                  currentMessageAt: _messageTime(history[first]),
                  previousMessageAt: _messageTime(previous),
                  currentUserText: [
                    for (final message in throughUser.skip(first))
                      if (message.isUser &&
                          !message.isRecalled &&
                          message.replyTurnId == turn.id)
                        message.text,
                  ].join('\n'),
                );
          _replyRequest = LunaRustBridge.beginRequest();
          await _dispatchLiveCompletion(
            turn: turn,
            gen: gen,
            card: card,
            requestId: _replyRequest,
            timeContext: timeContext,
            allMessages: [
              for (final message in throughUser)
                if (message.replyTurnId == turn.id ||
                    (message.replyTurnId == null &&
                        message.replyState != LunaReplyState.failed))
                  message,
            ],
          );
          if (turn.completedDirectlyFromInbox) {
            if (_isCurrentReply(conversationId, gen)) {
              _stopActiveReply();
              LunaDiagnostics.record(LunaEvent.chatReady);
              _scheduleMaintenance(conversationId);
              _drainReplyQueue();
            }
            return;
          }
        } else {
          final user = history[owner];
          _typingRhythm.begin(readCharacters: user.text.runes.length);
          final reply = _buildSimulatedReply(
            LunaOutgoingMessage(text: user.text, photos: user.photos),
          );
          _stageReply(turn, [(text: reply, quoteId: null)]);
        }
      }
      if (!_isCurrentReply(conversationId, gen)) return;
      await _deliverReplySegments(turn: turn, gen: gen);
    } on _LunaReplyFailure catch (error) {
      failure = error.event;
    } on TimeoutException {
      failure = LunaEvent.chatTimedOut;
    } catch (_) {
      failure = LunaEvent.chatFailed;
    }
    if (_isCurrentReply(conversationId, gen)) _finishReply(turn, failure);
  }

  void _finishReply(_LunaReplyTurn turn, LunaEvent? failure) {
    final conversationId = turn.conversationId;
    _stopActiveReply();
    final current = _messagesByConversation[conversationId]!;
    _saveReplyMessages(conversationId, [
      for (final message in current)
        if (message.replyTurnId != turn.id)
          message
        else if (failure == null)
          message.copyWith(completeReply: true, replyGroupId: turn.id)
        else if (message.isUser)
          message.markReplyFailed()
        else
          message,
    ]);
    if (failure != null || turn.useLiveApi) {
      LunaDiagnostics.record(
        failure ?? LunaEvent.chatReady,
        statusCode: turn.responseStatus,
        latencyMs: turn.responseLatencyMs,
      );
    }
    if (failure == null) {
      _scheduleMaintenance(conversationId);
      final card = _conversation(conversationId)?.characterCardId;
      if (card != null) unawaited(_refreshLiveState(card));
    }
    if (failure == null &&
        current.any(
          (m) => !m.isUser && !m.replyDeferred && m.replyTurnId == turn.id,
        )) {
      _scheduleFollowup(turn);
    }
    if (turn.inboxEventId case final id?) {
      unawaited(_ackDeliveredFollowup(id));
    }
    _drainReplyQueue();
  }

  void _endFollowupChain() {
    _followupTimer?.cancel();
    _followupTimer = null;
    _resumeFollowup = null;
    _followupAnchor = null;
    _editingUntil = null;
  }

  void _chatRouteCovered(String card) {
    if (_openCardId != card) return;
    _openCardId = null;
    _invalidateFollowupView();
    unawaited(LunaBackgroundBridge.setActiveForegroundRole(null));
  }

  void _chatRouteUncovered(String card) {
    if (_activeCardId != card) return;
    _openCardId = card;
    if (_foreground) {
      unawaited(LunaBackgroundBridge.setActiveForegroundRole(card));
    }
  }

  void _invalidateFollowupView() {
    _endFollowupChain();
    final turn = _activeReplyTurn;
    if (turn != null && turn.followup != null && turn.detachedJobId == null) {
      _finishReply(turn, null);
    }
  }

  void _scheduleFollowup(_LunaReplyTurn turn) {
    final delay = turn.followupDelay;
    final card = _activeCardId;
    final anchor = _followupAnchor;
    if (delay == null ||
        card == null ||
        anchor == null ||
        !_foreground ||
        _openCardId != card ||
        _replyQueue.isNotEmpty ||
        turn.followup?.wrapUp == true ||
        (turn.followup == null && turn.id != anchor)) {
      return;
    }
    final now = _nowMs();
    _followupStarted ??= now;
    if (turn.followup == null) _followupSustain = turn.sustain;
    final budget = _followupSustain ? 90 : 30;
    final limit = _followupSustain ? 10 : 3;
    final deadline = _followupStarted! + budget * 1000;
    final gap = delay.clamp(3, 10) * 1000 + _followupRounds * 200;
    final breatheUntil = now + 1800 + _followupRounds * 200;
    if (now + gap >= deadline || _followupRounds >= limit) return;
    void resume() {
      _followupTimer?.cancel();
      final tick = _nowMs();
      final due = math.max(
        breatheUntil,
        math.min(_editingUntil ?? 0, breatheUntil + 15000),
      );
      if (tick < due) {
        _followupTimer = Timer(Duration(milliseconds: due - tick), resume);
        return;
      }
      _resumeFollowup = null;
      _followupTimer = null;
      if (!_foreground ||
          _openCardId != card ||
          _followupAnchor != anchor ||
          _activeReplyTurn != null ||
          _replyQueue.isNotEmpty ||
          tick >= deadline) {
        return;
      }
      final elapsed = (tick - _followupStarted!) ~/ 1000;
      _earliestBubble = tick + gap - (breatheUntil - now);
      if (_earliestBubble! >= deadline) return;
      _followupRounds++;
      _enqueueReply(
        _LunaReplyTurn(
          turn.conversationId,
          'followup_${anchor}_$_followupRounds',
          useLiveApi: true,
          followup: ShortFollowupDto(
            elapsedSec: elapsed,
            budgetSec: budget,
            sustain: _followupSustain,
            wrapUp: deadline - tick <= 15000 || _followupRounds >= limit,
          ),
        )..systemPromptOverride = turn.systemPromptOverride,
      );
    }

    _resumeFollowup = resume;
    resume();
  }

  String _buildSimulatedReply(LunaOutgoingMessage outgoing) {
    final String cleaned = outgoing.text.trim();
    if (outgoing.photos.isNotEmpty && cleaned.isEmpty) {
      return '收到这张照片啦，画面很有质感，想让我帮你看看什么？';
    }
    if (outgoing.photos.isNotEmpty) {
      return '看到你发的照片啦，我在这儿听着呢，继续和我说说吧。';
    }
    if (cleaned.contains('你好') ||
        cleaned.contains('嗨') ||
        cleaned.contains('在吗')) {
      return '在的呀，今天想聊点什么？';
    }
    const List<String> replies = <String>[
      '我在呢，刚才那句收到啦。',
      '嗯嗯，听起来不错，要不要继续展开聊聊？',
      '好呀，随时告诉我你的想法。',
      '明白啦，这事交给我一起理一理吧。',
      '收到～有什么想继续聊的尽管说。',
    ];
    final String reply = replies[_replySeq % replies.length];
    _replySeq++;
    return reply;
  }

  bool sendMessage({
    required String cardId,
    required String scope,
    required LunaOutgoingMessage message,
    required List<LunaPickedPhoto> photos,
    required String? quoteId,
  }) {
    if (!_historyHydrated || _historyLoadFailed) return false;
    final String trimmedText = message.text.trim();
    if (trimmedText.isEmpty && photos.isEmpty) return false;

    final card = LunaRustBridge.characterCard(cardId);
    if (card == null) {
      onToast?.call('该角色卡已删除', isError: true);
      return false;
    }

    final useLiveApi =
        chatCompletion != null ||
        LunaRustBridge.textModelFor(card.id).value.primaryModel
            .trim()
            .isNotEmpty;

    final String singleLine = trimmedText.replaceAll('\n', ' ').trim();
    final String titleSource = singleLine.isNotEmpty ? singleLine : '图片对话';
    final titleRunes = titleSource.runes.take(27).toList(growable: false);
    final String summaryTitle = titleRunes.length > 26
        ? '${String.fromCharCodes(titleRunes.take(26))}…'
        : titleSource;

    final existingConv = conversationForCard(card.id);
    final String targetConversationId =
        existingConv?.id ?? 'chat_${_conversationSeq + 1}';
    final String userMessageId = 'msg_${++_messageSeq}';
    final validQuoteId = quoteSourceFor(card.id, quoteId)?.id;
    final current =
        _messagesByConversation[targetConversationId] ??
        const <LunaChatMessage>[];
    final replaced = _supersedeUnshownReply(targetConversationId, current);
    final delivering = _activeReplyTurn;
    final merging = _mergingReplyTurn;
    final turn =
        replaced.isEmpty &&
            merging != null &&
            merging.conversationId == targetConversationId &&
            merging.useLiveApi == useLiveApi
        ? merging
        : _LunaReplyTurn(
            targetConversationId,
            userMessageId,
            useLiveApi: useLiveApi,
          );

    _endFollowupChain();
    _followupAnchor = turn.id;
    _followupStarted = null;
    _followupSustain = false;
    _followupRounds = 0;
    final sentAt = DateTime.now();
    final LunaChatMessage userMessage = LunaChatMessage(
      id: userMessageId,
      sender: LunaMessageSender.user,
      text: trimmedText,
      photos: photos,
      sentAtMs: sentAt.millisecondsSinceEpoch,
      sentAtOffsetMinutes: sentAt.timeZoneOffset.inMinutes,
      localDate: sentAt.toIso8601String().substring(0, 10),
      replyToMessageId: validQuoteId,
      interjectedDuringReplyId:
          delivering?.conversationId == targetConversationId
          ? delivering!.id
          : null,
      replyTurnId: turn.id,
      replyState: LunaReplyState.pending,
    );

    final sentRevision = _composerDrafts.markSent(scope);
    _activeCardId = card.id;
    if (existingConv == null) {
      _conversationSeq++;
      _activeConversationId = targetConversationId;
      _conversationEntryMessageId = userMessageId;
      _conversations.insert(
        0,
        LunaConversationSummary(
          id: targetConversationId,
          title: summaryTitle,
          characterCardId: card.id,
        ),
      );
    } else {
      _activeConversationId = existingConv.id;
      if (existingConv.characterCardId != card.id) {
        final idx = _conversations.indexOf(existingConv);
        _conversations[idx] = existingConv.copyWith(characterCardId: card.id);
      }
    }

    _messagesByConversation[targetConversationId] =
        List<LunaChatMessage>.unmodifiable(<LunaChatMessage>[
          for (final previous in current)
            if (!replaced.contains(previous.replyTurnId))
              previous
            else if (!previous.isUser && !previous.replyDeferred)
              previous.copyWith(completeReply: true)
            else if (previous.isUser)
              previous.copyWith(
                replyTurnId: turn.id,
                replyState: LunaReplyState.pending,
                clearReaction: true,
              ),
          userMessage,
        ]);
    _emit();

    final saved = _persistChatHistory();
    unawaited(_composerDrafts.flush());
    if (sentRevision != null) {
      _runDetached(
        saved.then((committed) async {
          if (committed) await _composerDrafts.confirmSent(scope, sentRevision);
        }),
        LunaEvent.storageFailed,
      );
    }

    if (useLiveApi &&
        !turn.readingStarted &&
        _activeReplyTurn == null &&
        _replyQueue.isEmpty &&
        !_chatPaused &&
        _openCardId == cardId) {
      final previous = current
          .where((m) => !m.replyDeferred)
          .lastOrNull
          ?.sentAtMs;
      _typingRhythm.begin(
        readCharacters: trimmedText.runes.length,
        attention: _attentionFor(
          cardId,
          previous == null
              ? null
              : Duration(
                  milliseconds: sentAt.millisecondsSinceEpoch - previous,
                ),
        ),
      );
      turn.readingStarted = true;
    }
    _enqueueReply(turn, mergeSends: true, replacesActive: replaced.isNotEmpty);
    return true;
  }

  @override
  void dispose() {
    _endFollowupChain();
    if (_activeReplyTurn?.detachedJobId != null) _replyRequest = null;
    _disposed = true;
    unawaited(_composerDrafts.flush());
    if (identical(
      LunaRustBridge.syncHistoryBeforeMemoryRefresh,
      _memoryRefreshSync,
    )) {
      LunaRustBridge.syncHistoryBeforeMemoryRefresh = null;
      LunaRustBridge.cancelMemoryMaintenance();
    }
    if (identical(LunaRoleChatActions.clearRoleChat, clearRoleChat)) {
      LunaRoleChatActions.clearRoleChat = null;
    }
    if (identical(LunaRoleChatActions.deleteRoleChat, deleteRoleChat)) {
      LunaRoleChatActions.deleteRoleChat = null;
    }
    _queuedMaintenance.clear();
    for (final timer in _reflectionTimers.values) {
      timer.cancel();
    }
    _cancelPendingReply(retryable: false, resetPill: false);
    for (final completer in _detachedJobCompleters.values) {
      if (!completer.isCompleted) completer.complete();
    }
    _detachedJobCompleters.clear();
    topPillStatus.dispose();
    super.dispose();
  }
}

/// Root 3-tab shell hosting:
/// - Tab 0 (`Luna`): WeChat-style character message list
/// - Tab 1 (`朋友圈`): Reserved moments screen
/// - Tab 2 (`我`): Global settings & management hub
/// Floating above all tabs is [LunaFloatingNavigationDock].
