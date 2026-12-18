import 'dart:async';
import 'dart:convert' show utf8;
import 'dart:io' show File, FileSystemException, Platform;
import 'dart:math' as math;

import 'package:clock/clock.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_voice.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/chat/luna_role_chat_actions.dart';
import 'package:luna/services/luna_background_bridge.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_group_chats.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_sticker_library.dart';
import 'package:luna/services/luna_typing_rhythm.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/play.dart';
import 'package:luna/src/rust/api/private_chat.dart';
import 'package:luna/src/rust/api/proactive.dart' as rust_proactive;
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/api/reply_delivery.dart';
import 'package:luna/src/rust/api/stickers.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show PlatformInt64Util;

part 'chat/luna_background_sync.dart';
part 'chat/luna_chat_dispatch.dart';
part 'chat/luna_chat_history.dart';
part 'chat/luna_chat_media.dart';
part 'chat/luna_conversation_maintenance.dart';
part 'chat/luna_prompt_window.dart';
part 'chat/luna_reply_delivery.dart';
part 'chat/luna_reply_queue.dart';
part 'chat/luna_short_followup.dart';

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
    final watch = clock.stopwatch()..start();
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
  bool _foreground = true;

  static const int _encodedPhotoCacheBudget = 8 * 1024 * 1024;
  static const int _reactionLeadMs = 240;
  static const _interjectionContext =
      '本轮有用户消息是在你先前的回复投递中途发出的。历史按回复轮次排列，只保留上一轮实际发出的消息。'
      '有新内容就接着回应。若用户请你把上一轮说完，从已发出的部分接着说。用户明确要求再说一遍、引用或更正时，照实际要求回应。';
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
  final _loadingHistories = <String, Future<List<LunaChatMessage>>>{};
  final _prefixes = <String, LunaHistoryPrefix>{};
  final _loadingOlder = <String, Future<void>>{};
  final _historyRevisions = <String, int>{};
  final _pendingHistoryEdits = <PrivateChatEditDto>[];
  Map<String, LunaConversationSummary> _queuedHistoryConversations = const {};
  Map<String, int> _queuedHistoryDrafts = const {};
  (String?, int, int) _queuedHistoryState = (null, 0, 0);
  Map<String, LunaChatPreview> _historyPreviews = const {};
  final LunaComposerDrafts _composerDrafts = LunaComposerDrafts();
  late final LunaGroupChats groupChats = LunaGroupChats(_composerDrafts);
  final Map<String, bool> _queuedMaintenance = {};
  final Set<String> _maintaining = {};
  final _memoryIndexing = <String, Future<int?>>{};
  final Map<String, Timer> _reflectionTimers = {};
  int _composerPickToken = 0;
  final Map<String, int> _composerPickTokenByScope = <String, int>{};
  final _encodedPhotoCache = <(String, int), List<LunaEncodedPhoto>>{};
  final _replySessions = <String, _LunaReplySession>{};
  final _lastDeliveredByConversation =
      <String, ({LunaChatMessage message, int atMs})>{};
  final Map<String, Completer<void>> _detachedJobCompleters =
      <String, Completer<void>>{};
  final List<String> _mergedInboxEventIds = <String>[];
  Future<void>? _inboxSyncInFlight;
  bool _inboxSyncQueued = false;
  final ValueNotifier<LunaTopPillStatus> topPillStatus =
      ValueNotifier<LunaTopPillStatus>(LunaTopPillStatus.idle);

  late final Future<void> Function(String) _memoryRefreshSync =
      _syncHistoryForMemoryRefresh;
  late final Future<void> _historyReady;

  Future<void>? _memoryReconciliation;
  int _encodedPhotoCacheBytes = 0;
  bool _historyHydrated = false;
  bool _historyLoadFailed = false;
  bool _restoredFeed = false;
  bool _disposed = false;

  String? _activeCardId;
  String? _activeConversationId;
  // The reply session can outlive its chat route while the list is visible.
  String? _openCardId;
  String? _conversationEntryMessageId;
  int _conversationSeq = 0;
  int _messageSeq = 0;
  int _replySeq = 0;
  int _detachedAttempt = 0;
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
  LunaChatMessage? get recallPreview =>
      _replySessions[_openCardId]?.recallPreview;

  static int _epochMs() => clock.now().millisecondsSinceEpoch;

  _LunaReplySession _replySession(String cardId) =>
      _replySessions.putIfAbsent(cardId, () {
        void onTypingChanged() {
          _refreshTopPillForCurrentRole();
          _emit();
        }

        final reading = LunaTypingRhythm(onTypingChanged, nowMs: _epochMs);
        final incoming = LunaTypingRhythm(onTypingChanged, nowMs: _epochMs);
        return _LunaReplySession(cardId, reading, incoming);
      });

  bool isTypingForCard(String cardId) =>
      _replySessions[cardId]?.isTyping == true;

  ({LunaChatMessage message, int atMs})? lastDeliveredReply(
    String conversationId,
  ) => _lastDeliveredByConversation[conversationId];

  Future<void> waitForHistoryReady() => _historyReady;
  LunaComposerDrafts get composerDrafts => _composerDrafts;
  List<LunaConversationSummary> get conversations =>
      List<LunaConversationSummary>.unmodifiable(_conversations);
  bool isRoleHistoryReady(String cardId) {
    final conversation = conversationForCard(cardId);
    return _historyHydrated &&
        !_historyLoadFailed &&
        (conversation == null ||
            _messagesByConversation.containsKey(conversation.id));
  }

  LunaChatPreview conversationPreview(String id) {
    final messages = _messagesByConversation[id];
    if (messages != null) return LunaChatStorage.previewForMessages(messages);
    return _historyPreviews[id] ?? (message: null, lastAtMs: null);
  }

  void _emit() {
    if (!_disposed) notifyListeners();
  }

  void _refreshTopPillForCurrentRole() {
    if (_disposed) return;
    final session = _replySessions[_openCardId];
    topPillStatus.value = session?.isTyping == true
        ? LunaTopPillStatus.typing
        : LunaTopPillStatus.idle;
  }

  void handleMemoryPressure() {
    _encodedPhotoCache.clear();
    _encodedPhotoCacheBytes = 0;
  }

  void handleLifecycleState(AppLifecycleState state) {
    _foreground = state == AppLifecycleState.resumed;
    groupChats.setForeground(_foreground);
    if (!_foreground) _invalidateFollowupView();
    if (state == AppLifecycleState.hidden ||
        state == AppLifecycleState.paused ||
        state == AppLifecycleState.detached) {
      unawaited(_composerDrafts.flush());
    }
    if (_foreground) {
      unawaited(LunaBackgroundBridge.setActiveForegroundRole(_openCardId));
      unawaited(syncBackgroundInbox());
    } else if (state == AppLifecycleState.paused ||
        state == AppLifecycleState.detached) {
      unawaited(LunaBackgroundBridge.setActiveForegroundRole(null));
      if (LunaBackgroundBridge.isDetachedExecutionAvailable) {
        for (final session in _replySessions.values) {
          _finishMergeWindow(session);
        }
      }
      if (_historyHydrated && !_historyLoadFailed) {
        runLunaDetached(
          LunaChatStorage.flushPending(),
          LunaEvent.storageFailed,
        );
      }
    }
  }

  Future<void> syncBackgroundInbox() async {
    await _historyReady;
    if (_disposed || _historyLoadFailed) return;
    await _syncBackgroundInboxInternal();
  }

  void handleNativeDetachedJobUpdated(LunaNativeDetachedJob job) {
    if (!_disposed) unawaited(_handleNativeDetachedJobUpdated(job));
  }

  void handleNativeGroupProactiveUpdated(String groupId) {
    if (_disposed) return;
    runLunaDetached(() async {
      await syncBackgroundInbox();
      if (!_disposed) await groupChats.refreshProactiveTyping(groupId);
    }(), LunaEvent.backgroundFailed);
  }

  Future<void> _handleNativeDetachedJobUpdated(
    LunaNativeDetachedJob job,
  ) async {
    await syncBackgroundInbox();
    if (_disposed || !job.isFailed) return;
    final turn = _replySessions[job.cardId]?.active;
    if (turn != null &&
        turn.detachedJobId == job.jobId &&
        !turn.stagedFromInbox) {
      turn.detachedErrorEvent = LunaDiagnostics.chatFailureFor(
        0,
        job.error ?? '',
      );
      _signalDetachedResult(job.jobId);
    }
  }

  LunaConversationSummary? conversationForCard(String cardId) {
    final String defaultId = LunaRustBridge.defaultCharacterCardId;
    for (final conv in _conversations) {
      if (!conv.isGroup && conv.characterCardIdOr(defaultId) == cardId) {
        return conv;
      }
    }
    return null;
  }

  String composerScopeForCard(String cardId) {
    final conv = conversationForCard(cardId);
    final role = LunaComposerDrafts.roleScope(cardId);
    if (conv == null) return role;
    final chat = LunaComposerDrafts.chatScope(conv.id);
    // A sticker or pin can create a conversation without consuming its draft.
    if (_composerDrafts[chat] == null &&
        (_composerDrafts[role] != null ||
            _composerPickTokenByScope.containsKey(role))) {
      return role;
    }
    return chat;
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
      if (!conv.isGroup && conv.id == id) return conv;
    }
    return null;
  }

  Future<void> enterRoleChat(String cardId) async {
    if (_disposed) return;
    if (_openCardId != cardId) _invalidateFollowupView();
    _openCardId = cardId;
    if (!_historyHydrated) {
      await _historyReady;
    }
    if (_disposed || _historyLoadFailed || _openCardId != cardId) return;
    final previousConvId = _activeConversationId;
    final nextConvId = conversationForCard(cardId)?.id;
    if (nextConvId != null &&
        !_messagesByConversation.containsKey(nextConvId)) {
      try {
        await _ensureConversationHistory(nextConvId);
      } on String catch (error) {
        _reportHistoryLoadFailure(error);
        return;
      }
      if (_disposed || _openCardId != cardId) return;
      if (conversationForCard(cardId)?.id != nextConvId) {
        return enterRoleChat(cardId);
      }
    }
    if (previousConvId != null && previousConvId != nextConvId) {
      _scheduleMaintenance(previousConvId, flushTail: true);
    }
    _activeCardId = cardId;
    _activeConversationId = nextConvId;
    _conversationEntryMessageId = null;
    if (LunaRustBridge.activeCharacterCard.id != cardId &&
        LunaRustBridge.characterCard(cardId) != null) {
      unawaited(LunaRustBridge.selectCharacterCard(cardId));
    }
    if (nextConvId != null) {
      _setUnread(nextConvId, false);
      _scheduleMaintenance(nextConvId);
    }
    unawaited(_persistChatChanges());
    if (_foreground) {
      unawaited(LunaBackgroundBridge.setActiveForegroundRole(cardId));
    }
    _refreshTopPillForCurrentRole();
    _emit();
  }

  void leaveRoleChat(String cardId, {bool fromDispose = false}) {
    if (_disposed || _openCardId != cardId) return;
    _invalidateFollowupView();
    _openCardId = null;
    _refreshTopPillForCurrentRole();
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

  Future<bool> attachComposerPhoto(String scope, {bool capture = false}) async {
    if (_disposed ||
        !_historyHydrated ||
        _historyLoadFailed ||
        _composerPickTokenByScope.containsKey(scope)) {
      return false;
    }
    final int token = ++_composerPickToken;
    _composerPickTokenByScope[scope] = token;
    try {
      final picked = capture
          ? await LunaPhotoPicker.capturePhoto()
          : await LunaPhotoPicker.pickPhoto(requireGalleryPermission: true);
      if (_disposed ||
          picked == null ||
          _composerPickTokenByScope[scope] != token) {
        return false;
      }
      final staged = await _composerDrafts.stagePhoto(picked);
      if (_disposed || _composerPickTokenByScope[scope] != token) {
        await _composerDrafts.discardStagedPhoto(staged);
        return false;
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
      return true;
    } catch (error) {
      final code = error is PlatformException ? error.code : null;
      final message = LunaPhotoPicker.errorMessage(error);
      if (code == null || !code.endsWith('_PERMISSION_DENIED')) {
        LunaDiagnostics.record(LunaEvent.storageFailed);
      }
      if (!_disposed && _composerPickTokenByScope[scope] == token) {
        onToast?.call(message, isError: true);
      }
      return false;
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
    await _persistChatChanges();
  }

  Future<void> clearRoleChat(String cardId) async {
    await _historyReady;
    if (_disposed) return;
    if (_historyLoadFailed) throw '无法读取单聊记录';
    final conv = conversationForCard(cardId);
    if (conv == null) {
      await _composerDrafts.forgetRole(cardId);
      await _persistChatChanges();
      _emit();
      return;
    }
    final String convId = conv.id;
    final oldMessages = await _historyForDeletion(convId);
    if (_disposed || _conversation(convId) == null) return;
    if (_openCardId == cardId) _endFollowupChain();
    final session = _replySessions[cardId];
    final discardedEvents = <String>{
      for (final turn in [
        ?session?.active,
        ?session?.activeInbox,
        ...?session?.inboxQueue,
      ])
        ?turn.inboxEventId,
    };
    // A sync already in progress must not restore bubbles the user cleared.
    for (final id in discardedEvents) {
      _rememberMergedEventId(id);
    }
    _cancelPendingReply(cardId);
    _queuedMaintenance.remove(convId);
    _lastDeliveredByConversation.remove(convId);
    _evictCachedPhotos(oldMessages);

    _messagesByConversation.remove(convId);
    _prefixes.remove(convId);
    _historyRevisions.remove(convId);
    if (conv.isPinned) {
      final replacementId = 'chat_${++_conversationSeq}';
      _conversations[_conversations.indexOf(conv)] = LunaConversationSummary(
        id: replacementId,
        title: LunaRustBridge.displayNameFor(cardId),
        characterCardId: cardId,
        isPinned: true,
      );
      _messagesByConversation[replacementId] = const <LunaChatMessage>[];
      if (_activeConversationId == convId) {
        _activeConversationId = replacementId;
      }
    } else {
      _conversations.remove(conv);
      if (_activeConversationId == convId) {
        _activeConversationId = null;
      }
    }
    _conversationEntryMessageId = null;
    _emit();

    final bool saved = await _persistChatChanges();
    if (!saved && LunaChatStorage.isPersistenceAvailable) {
      throw '无法清空单聊记录';
    }
    if (saved) {
      if (discardedEvents.isNotEmpty) {
        await LunaRustBridge.ackBackgroundInboxEvents(discardedEvents.toList());
      }
      await _composerDrafts.forgetConversation(convId);
      await _composerDrafts.forgetRole(cardId);
      await _persistChatChanges();
      try {
        await _memoryReconciliation;
        await LunaRustBridge.deleteMemoryHistory(convId, cardId);
      } catch (error) {
        LunaDiagnostics.recordMemoryHistoryFailure(error);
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
    if (_disposed) return;
    if (_historyLoadFailed) throw '无法读取单聊记录';
    final conv = conversationForCard(cardId);
    final oldMessages = conv == null
        ? const <LunaChatMessage>[]
        : await _historyForDeletion(conv.id);
    if (_disposed || (conv != null && _conversation(conv.id) == null)) return;
    if (_openCardId == cardId) _endFollowupChain();
    _cancelPendingReply(cardId);
    if (conv != null) {
      if (_activeConversationId == conv.id) {
        _activeConversationId = null;
      }
      _queuedMaintenance.remove(conv.id);
      _lastDeliveredByConversation.remove(conv.id);
      _conversations.remove(conv);
      _messagesByConversation.remove(conv.id);
      _prefixes.remove(conv.id);
      _historyRevisions.remove(conv.id);
    }
    if (_activeCardId == cardId) {
      _activeCardId = null;
    }
    if (_openCardId == cardId) _openCardId = null;
    _evictCachedPhotos(oldMessages);
    _emit();

    final bool saved = await _persistChatChanges();
    if (!saved && LunaChatStorage.isPersistenceAvailable) {
      throw '无法删除单聊记录';
    }
    if (saved) {
      if (conv != null) {
        await _composerDrafts.forgetConversation(conv.id);
        await LunaChatStorage.deleteConversationMedia(
          conv.id,
          deletedMessages: oldMessages,
        );
      }
      await _composerDrafts.forgetRole(cardId);
      await _persistChatChanges();
    }
  }

  void updateMergeTyping(String text, {String? cardId}) {
    cardId ??= _openCardId;
    if (cardId == null) return;
    final editing = text.trim().isNotEmpty;
    final session = _replySessions[cardId];
    if (_openCardId == cardId) {
      _editingUntil = editing ? _nowMs() + 6000 : null;
      if (editing && session?.active?.followup != null) {
        _invalidateFollowupView();
      } else {
        _resumeFollowup?.call();
      }
    }
    if (session == null || session.merging == null) return;
    session.mergeTypingTimer?.cancel();
    session.mergeTypingTimer = null;
    if (editing) {
      session.mergeTypingTimer = Timer(_mergeTypingDelay, () {
        session.mergeTypingTimer = null;
        if (session.mergeSendTimer == null) _finishMergeWindow(session);
      });
    } else if (session.mergeSendTimer == null) {
      _finishMergeWindow(session);
    }
  }

  // An opening is only a preview until the first user message commits with it.
  // Browsing a card must not create an empty conversation or schedule maintenance.
  LunaChatMessage? _opening(String cardId) {
    if (!_historyHydrated || _historyLoadFailed) return null;
    final text = LunaRustBridge.characterCard(cardId)?.openingStatement.trim();
    if (text == null || text.isEmpty) return null;
    return LunaChatMessage(
      id: 'opening_$cardId',
      sender: LunaMessageSender.ai,
      text: text,
    );
  }

  bool hasEarlierMessages(String id) => _prefixes.containsKey(id);

  LunaChatMessage? earlierQuote(String id, String messageId) =>
      _prefixes[id]?.sources[messageId];

  Future<void> loadEarlierMessages(String id) async {
    if (_disposed || !_prefixes.containsKey(id)) return;
    try {
      await _loadOlder(id);
    } on String catch (error) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      if (!_disposed && id == _activeConversationId) {
        onToast?.call(error, isError: true);
      }
    }
  }

  LunaChatMessage? quoteSourceFor(String cardId, String? messageId) {
    if (messageId == null) {
      _quoteIndexedMessages = null;
      _quoteSources = const {};
      return null;
    }
    final String? convId = conversationForCard(cardId)?.id;
    if (convId == null) {
      return messageId == 'opening_$cardId' ? _opening(cardId) : null;
    }
    final messages = _messagesByConversation[convId];
    if (!identical(messages, _quoteIndexedMessages)) {
      _quoteSources = {
        for (final message in (messages ?? const <LunaChatMessage>[]).reversed)
          if (!message.isRecalled && !message.replyDeferred)
            message.id: message,
      };
      _quoteIndexedMessages = messages;
    }
    final source = _quoteSources[messageId] ?? earlierQuote(convId, messageId);
    return source?.isRecalled == true ? null : source;
  }

  List<LunaChatMessage> visibleMessagesForCard(String cardId) {
    final String? convId = conversationForCard(cardId)?.id;
    if (convId == null) return [?_opening(cardId)];
    final List<LunaChatMessage> messages =
        _messagesByConversation[convId] ?? const <LunaChatMessage>[];
    final session = _replySessions[cardId];
    final recall = session?.recallPreview;
    final reaction = session?.reactionPreview;
    final cached = _feedProjection;
    if (cached != null &&
        identical(cached.source, messages) &&
        identical(cached.recall, recall) &&
        cached.reaction == reaction) {
      return cached.visible;
    }

    // Older calls only stored individual turns. Anchor one outgoing record
    // at the last turn, unless a real record exists (even across pages).
    Map<String, LunaChatMessage>? calls;
    for (final message in messages) {
      final call = message.callId;
      if (call == null || call == LunaVoice.activeCall) continue;
      calls ??= {};
      if (calls[call]?.isCallRecord != true) calls[call] = message;
    }
    List<LunaChatMessage>? visible;
    for (var i = 0; i < messages.length; i++) {
      final message = messages[i];
      final next = switch (message) {
        _ when message.replyDeferred => null,
        _ when message.isCallTranscript => null,
        _ when recall?.id == message.id => recall,
        _ when reaction?.messageId == message.id => message.copyWith(
          reactionEmoji: reaction!.emoji,
        ),
        _ => message,
      };
      if (!identical(next, message)) visible ??= messages.sublist(0, i);
      if (next != null) visible?.add(next);
      if (message.callId case final call?
          when !message.isCallRecord && identical(calls?[call], message)) {
        visible ??= messages.sublist(0, i + 1);
        visible.add(
          LunaChatMessage(
            id: call,
            callId: call,
            sender: LunaMessageSender.user,
            text: '语音通话',
            sentAtMs: message.sentAtMs,
            sentAtOffsetMinutes: message.sentAtOffsetMinutes,
            localDate: message.localDate,
          ),
        );
      }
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
    final source =
        _messagesByConversation[conversationId]
            ?.where((message) => message.id == sourceId)
            .firstOrNull ??
        earlierQuote(conversationId, sourceId);
    return source != null &&
            source.isUser &&
            !source.isRecalled &&
            !source.isCallTranscript &&
            !source.isCallRecord
        ? source.id
        : null;
  }

  void retryReply(String cardId, String messageId) {
    final String? conversationId = conversationForCard(cardId)?.id;
    if (conversationId == null || _openCardId != cardId || !_foreground) {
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
    _enqueueReply(
      _LunaReplyTurn(
          _replySession(cardId),
          conversationId,
          turnId,
          useLiveApi: true,
        )
        ..retry = true
        ..userSentAtMs = target!.sentAtMs,
    );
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

  void chatRouteCovered(String card) {
    if (_openCardId != card) return;
    _openCardId = null;
    _refreshTopPillForCurrentRole();
    _invalidateFollowupView(card);
    unawaited(LunaBackgroundBridge.setActiveForegroundRole(null));
  }

  void chatRouteUncovered(String card) {
    if (_activeCardId != card) return;
    _openCardId = card;
    final conv = conversationForCard(card);
    if (conv != null && _setUnread(conv.id, false)) {
      _emit();
      unawaited(_persistChatChanges());
    }
    _refreshTopPillForCurrentRole();
    if (_foreground) {
      unawaited(LunaBackgroundBridge.setActiveForegroundRole(card));
    }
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
  }) => _sendUserMessage(
    cardId: cardId,
    draftScope: scope,
    text: message.text,
    photos: photos,
    quoteId: quoteId,
  );

  Future<bool> sendVoice(
    String cardId,
    String text,
    Uint8List bytes,
    String? quote,
  ) async {
    if (!isRoleHistoryReady(cardId)) return false;
    final previous = conversationForCard(cardId)?.id;
    final owner = previous ?? 'chat_${++_conversationSeq}';
    final path = LunaChatStorage.voicePath(
      owner,
      'mic_${clock.now().microsecondsSinceEpoch}',
    );
    await LunaChatStorage.saveVoice(path, bytes);
    final sent =
        !_disposed &&
        conversationForCard(cardId)?.id == previous &&
        _sendUserMessage(
          cardId: cardId,
          text: text,
          quoteId: quote,
          voicePath: path,
          reservedConversationId: owner,
        );
    if (!sent) await (await LunaChatStorage.voiceFile(path)).delete();
    return sent;
  }

  bool canCall(String card) {
    final session = _replySessions[card];
    return isRoleHistoryReady(card) &&
        (session == null ||
            session.current == null &&
                session.merging == null &&
                session.queue.isEmpty &&
                session.inboxQueue.isEmpty);
  }

  // An encounter has one persistent contact ID. If saving was interrupted,
  // retry the pending history commit rather than inserting a second copy.
  Future<void> adoptEncounter(PlayDto encounter) async {
    await _historyReady;
    if (_disposed || _historyLoadFailed || !encounter.head.encounter) {
      throw '会话不可用';
    }
    final head = encounter.head;
    final card = await encounterContact(id: head.id, revision: head.revision);
    if (LunaRustBridge.characterCard(card.id) == null) {
      await LunaRustBridge.saveCharacterCardEntry(card, setActive: false);
    }
    if (_disposed) throw '会话不可用';
    if (conversationForCard(card.id) == null) {
      final id = 'chat_${++_conversationSeq}';
      _conversations.insert(
        0,
        LunaConversationSummary(id: id, title: card.name, characterCardId: card.id),
      );
      final history = <LunaChatMessage>[];
      for (final line in encounter.lines) {
        final at = DateTime.fromMillisecondsSinceEpoch(line.at);
        history.add(LunaChatMessage(
          id: 'msg_${++_messageSeq}',
          sender: line.speaker == 'me' ? LunaMessageSender.user : LunaMessageSender.ai,
          text: line.text,
          isSystemEvent: line.speaker.isEmpty,
          sentAtMs: line.at,
          sentAtOffsetMinutes: at.timeZoneOffset.inMinutes,
          localDate: at.toIso8601String().substring(0, 10),
        ));
      }
      _stageChatMessages(id, history);
    }
    if (!await _persistChatChanges()) throw '聊天记录未保存，请重试';
    _emit();
    await deletePlay(id: head.id, revision: head.revision);
  }

  Future<String> appendCallLine(
    String card,
    String call,
    String text, {
    required bool user,
    LunaPickedPhoto? photo,
  }) => _appendCallMessage(card, call, text, user: user, photo: photo);

  Future<void> finishCall(
    String card,
    String call,
    Duration elapsed, {
    required bool userInitiated,
  }) => _appendCallMessage(
    card,
    call,
    '通话时长 ${callDuration(elapsed)}',
    user: userInitiated,
    record: true,
  );

  Future<String> _appendCallMessage(
    String card,
    String call,
    String text, {
    required bool user,
    LunaPickedPhoto? photo,
    bool record = false,
  }) async {
    if (_disposed ||
        !isRoleHistoryReady(card) ||
        LunaRustBridge.characterCard(card) == null) {
      throw StateError('会话不可用');
    }
    final existing = conversationForCard(card);
    final id = existing?.id ?? 'chat_${++_conversationSeq}';
    final photos = photo == null
        ? const <LunaPickedPhoto>[]
        : await LunaChatStorage.persistConversationPhotos(
            conversationId: id,
            photos: [photo],
          );
    if (photo != null &&
        (_disposed ||
            LunaVoice.activeCall != call ||
            conversationForCard(card)?.id != existing?.id)) {
      if (photos.single.path != photo.path) {
        await File(photos.single.path).delete();
      }
      throw StateError('通话已结束或会话已改变');
    }
    if (existing == null) {
      _conversations.insert(
        0,
        LunaConversationSummary(id: id, title: '语音通话', characterCardId: card),
      );
      if (_activeCardId == card) _activeConversationId = id;
    }
    final now = clock.now();
    _endFollowupChain();
    final messageId = record ? call : 'msg_${++_messageSeq}';
    _stageChatMessages(id, [
      if (existing == null) ?_opening(card),
      ...?_messagesByConversation[id],
      LunaChatMessage(
        id: messageId,
        photos: photos,
        sender: user ? LunaMessageSender.user : LunaMessageSender.ai,
        text: text,
        callId: call,
        sentAtMs: now.millisecondsSinceEpoch,
        sentAtOffsetMinutes: now.timeZoneOffset.inMinutes,
        localDate: now.toIso8601String().substring(0, 10),
      ),
    ], memoryChanged: !record);
    _emit();
    if (!record && user && LunaRustBridge.hasMemoryStorage) {
      runLunaDetached(
        _recordUserActivityAndSyncSchedule(card, id, now),
        LunaEvent.backgroundFailed,
      );
    }
    if (!await _persistChatChanges()) throw StateError('通话记录未保存');
    if (!record && !_disposed) _scheduleMaintenance(id);
    return messageId;
  }

  ({List<ChatTurnInput> turns, int start}) callHistory(
    String card,
    String call, {
    Map<String, LunaEncodedPhoto> photos = const {},
  }) {
    final id = conversationForCard(card)?.id;
    // Call context needs the speakers' actual words, not the feed's call record.
    final messages = id == null
        ? [?_opening(card)]
        : [
            for (final m
                in _messagesByConversation[id] ?? const <LunaChatMessage>[])
              if (!m.replyDeferred && !m.isCallRecord) m,
          ];
    final skip = math.max(0, messages.length - 48);
    return (
      start: (_prefixes[id]?.count ?? 0) + skip,
      turns: callTurns(messages.skip(skip), call, photos: photos),
    );
  }

  // Channel changes are prompt metadata, never new chat or memory entries.
  static List<ChatTurnInput> callTurns(
    Iterable<LunaChatMessage> messages,
    String call, {
    Map<String, LunaEncodedPhoto> photos = const {},
  }) {
    final history = messages
        .where(
          (m) =>
              !m.isRecalled &&
              !m.isCallRecord &&
              (m.hasText || m.isUser && m.hasPhotos && m.callId != null) &&
              m.replyState != LunaReplyState.failed,
        )
        .toList();
    final first = history.indexWhere((m) => m.callId == call);
    final before = (first < 0 ? history.length : first) - 1;
    String? previous;
    final turns = <ChatTurnInput>[];
    for (final (index, m) in history.indexed) {
      final channel = m.callId == call
          ? '本次通话'
          : m.callId != null
          ? '此前通话'
          : m.voicePath != null
          ? '语音条'
          : '文字';
      final at = index == before ? _messageTime(m)?.split('.').first : null;
      final label = at != null
          ? '[$channel $at] '
          : channel != previous
          ? '[$channel] '
          : '';
      previous = channel;
      turns.add(
        ChatTurnInput(
          role: m.isUser ? 'user' : 'assistant',
          content: '$label${m.hasText ? m.text : '（分享了一张照片）'}',
          images: [
            if (m.callId == call && m.isUser && m.hasPhotos)
              if (photos[m.id] case final image?)
                ChatImageInput(
                  mimeType: image.mimeType,
                  base64Data: image.base64Data,
                ),
          ],
        ),
      );
    }
    return turns;
  }

  Future<String?> sendSticker(String cardId, StickerDto sticker) async {
    if (_disposed || !_historyHydrated || _historyLoadFailed) return null;
    final previousId = conversationForCard(cardId)?.id;
    final targetId = previousId ?? 'chat_${++_conversationSeq}';
    bool sent = false;
    try {
      final attachment = await LunaStickerLibrary.user.archiveForChat(
        sticker,
        targetId,
      );
      if (_disposed ||
          _openCardId != cardId ||
          (previousId != null &&
              previousId != conversationForCard(cardId)?.id)) {
        return null;
      }
      sent = _sendUserMessage(
        cardId: cardId,
        sticker: attachment,
        reservedConversationId: targetId,
      );
      return sent ? _conversationEntryMessageId : null;
    } on FileSystemException {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      if (!_disposed && _openCardId == cardId) {
        onToast?.call('无法发送表情包', isError: true);
      }
      return null;
    } finally {
      if (!sent && previousId == null) {
        await LunaChatStorage.deleteConversationMedia(targetId);
      }
    }
  }

  bool _sendUserMessage({
    required String cardId,
    String? draftScope,
    String text = '',
    List<LunaPickedPhoto> photos = const [],
    String? quoteId,
    LunaStickerAttachment? sticker,
    String? reservedConversationId,
    String? voicePath,
  }) {
    if (!isRoleHistoryReady(cardId)) return false;
    final String trimmedText = text.trim();
    if (trimmedText.isEmpty && photos.isEmpty && sticker == null) return false;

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
    final String titleSource = singleLine.isNotEmpty
        ? singleLine
        : (sticker == null ? '图片对话' : '表情包');
    final titleRunes = titleSource.runes.take(27).toList(growable: false);
    final String summaryTitle = titleRunes.length > 26
        ? '${String.fromCharCodes(titleRunes.take(26))}…'
        : titleSource;

    final existingConv = conversationForCard(card.id);
    final String targetConversationId =
        existingConv?.id ??
        reservedConversationId ??
        'chat_${++_conversationSeq}';
    final String userMessageId = 'msg_${++_messageSeq}';
    final validQuoteId = quoteSourceFor(card.id, quoteId)?.id;
    final current =
        _messagesByConversation[targetConversationId] ??
        const <LunaChatMessage>[];
    final session = _replySession(cardId);
    final (replaced, interrupted, retainedBubble) = _interruptReplyOnSend(
      session,
      current,
    );
    final completedInterruption =
        interrupted != null && !_isCurrentReply(interrupted);
    final merging = session.merging;
    final turn =
        replaced.isEmpty &&
            merging != null &&
            merging.conversationId == targetConversationId &&
            merging.useLiveApi == useLiveApi
        ? merging
        : _LunaReplyTurn(
            session,
            targetConversationId,
            userMessageId,
            useLiveApi: useLiveApi,
          );

    _endFollowupChain();
    _followupAnchor = turn.id;
    _followupStarted = null;
    _followupSustain = false;
    _followupRounds = 0;
    final sentAt = clock.now();
    turn.userSentAtMs = sentAt.millisecondsSinceEpoch;
    final LunaChatMessage userMessage = LunaChatMessage(
      id: userMessageId,
      sender: LunaMessageSender.user,
      text: trimmedText,
      voicePath: voicePath,
      photos: photos,
      sticker: sticker,
      sentAtMs: sentAt.millisecondsSinceEpoch,
      sentAtOffsetMinutes: sentAt.timeZoneOffset.inMinutes,
      localDate: sentAt.toIso8601String().substring(0, 10),
      replyToMessageId: validQuoteId,
      interjectedDuringReplyId: interrupted?.id,
      replyTurnId: turn.id,
      replyState: LunaReplyState.pending,
    );

    final sentRevision = draftScope == null
        ? null
        : _composerDrafts.markSent(draftScope);
    _activeCardId = card.id;
    _conversationEntryMessageId = userMessageId;
    if (existingConv == null) {
      _activeConversationId = targetConversationId;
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

    // Commit the shortened schedule with the send so recovery can only
    // resume the retained bubble.
    _stageChatMessages(targetConversationId, [
      if (existingConv == null) ?_opening(cardId),
      for (final previous in current)
        if (interrupted != null && previous.replyTurnId == interrupted.id) ...[
          if (!previous.replyDeferred || previous.id == retainedBubble?.id)
            completedInterruption
                ? previous.copyWith(
                    completeReply: true,
                    replyGroupId: interrupted.id,
                  )
                : previous,
        ] else if (!replaced.contains(previous.replyTurnId))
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
    if (LunaRustBridge.hasMemoryStorage) {
      runLunaDetached(
        _recordUserActivityAndSyncSchedule(
          card.id,
          targetConversationId,
          sentAt,
        ),
        LunaEvent.backgroundFailed,
      );
    }
    _emit();

    final saved = _persistChatChanges();
    if (interrupted != null) {
      if (current.any(
        (m) =>
            m.replyTurnId == interrupted.id &&
            m.replyDeferred &&
            m.id != retainedBubble?.id,
      )) {
        _trimInterruptedReplyNotifications(interrupted, retainedBubble, saved);
      }
      if (completedInterruption) {
        _recordReplyOutcome(interrupted, null, saved);
      }
    }
    unawaited(_composerDrafts.flush());
    if (sentRevision != null) {
      runLunaDetached(
        saved.then((committed) async {
          if (committed) {
            await _composerDrafts.confirmSent(draftScope!, sentRevision);
          }
        }),
        LunaEvent.storageFailed,
      );
    }

    if (session.active == null &&
        (session.queue.isEmpty || identical(session.queue.first, turn))) {
      int? previous;
      var characters = trimmedText.runes.length;
      var photoCount = userMessage.visualAttachmentCount;
      for (final message in current.reversed) {
        if (message.replyDeferred) continue;
        if (message.replyTurnId != turn.id &&
            !replaced.contains(message.replyTurnId)) {
          previous = message.sentAtMs;
          break;
        }
        if (message.isUser) {
          characters += message.text.runes.length;
          photoCount += message.visualAttachmentCount;
        }
      }
      turn.reading = _beginTurnReading(
        turn,
        sentAtMs: sentAt.millisecondsSinceEpoch,
        characters: characters,
        photos: photoCount,
        gap: previous == null
            ? null
            : Duration(milliseconds: sentAt.millisecondsSinceEpoch - previous),
      );
    }
    _enqueueReply(turn, mergeSends: true, replacesActive: replaced.isNotEmpty);
    return true;
  }

  @override
  void dispose() {
    _endFollowupChain();
    _disposed = true;
    groupChats.dispose();
    unawaited(_composerDrafts.flush());
    if (identical(
      LunaRustBridge.syncHistoryBeforeMemoryRefresh,
      _memoryRefreshSync,
    )) {
      LunaRustBridge.syncHistoryBeforeMemoryRefresh = null;
      LunaRustBridge.cancelMemoryMaintenance();
    }
    if (LunaRoleChatActions.clearRoleChat == clearRoleChat) {
      LunaRoleChatActions.clearRoleChat = null;
    }
    if (LunaRoleChatActions.deleteRoleChat == deleteRoleChat) {
      LunaRoleChatActions.deleteRoleChat = null;
    }
    _queuedMaintenance.clear();
    for (final timer in _reflectionTimers.values) {
      timer.cancel();
    }
    for (final cardId in _replySessions.keys.toList()) {
      _cancelPendingReply(cardId, cancelDetached: false);
    }
    for (final completer in _detachedJobCompleters.values) {
      if (!completer.isCompleted) completer.complete();
    }
    _detachedJobCompleters.clear();
    topPillStatus.dispose();
    super.dispose();
  }
}
