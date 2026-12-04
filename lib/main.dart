import 'dart:async';
import 'dart:convert' show utf8;
import 'dart:io' show FileSystemException, Platform;
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/luna_chat_list_screen.dart';
import 'package:luna/screens/moments_screen.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/screens/role_settings_screen.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/screens/startup_agreement.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_directive_sanitizer.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_typing_rhythm.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_floating_navigation_dock.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_top_status_pill.dart';
import 'package:luna/widgets/luna_update_island.dart';

part 'luna_conversation_maintenance.dart';

final _appNavigator = GlobalKey<NavigatorState>();

void _runDetached(Future<dynamic> task, LunaEvent failure) {
  unawaited(
    task.then<void>(
      (_) {},
      onError: (Object error, StackTrace trace) {
        LunaDiagnostics.record(failure);
      },
    ),
  );
}

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  configureLunaSystemUi();
  // Pre-warm both Impeller optical shaders in parallel with widget tree build.
  _runDetached(LiquidGlassShaderCache.preloadAll(), LunaEvent.backgroundFailed);
  runApp(const LunaApp(onEnter: _scheduleLunaUpdateCheck));
  WidgetsBinding.instance.addPostFrameCallback((_) {
    if (kDebugMode) {
      debugPrint(
        '[Luna] Impeller ImageFilter.shader supported: '
        '${ui.ImageFilter.isShaderFilterSupported}',
      );
    }
    _runDetached(LunaRustBridge.ensureInitialized(), LunaEvent.engineFailed);
    Timer(const Duration(seconds: 1), () {
      LunaDiagnostics.record(LunaEvent.launch);
      _runDetached(LunaDiagnostics.initialize(), LunaEvent.storageFailed);
    });
  });
}

void _scheduleLunaUpdateCheck() {
  Timer(const Duration(seconds: 1), () {
    final context = _appNavigator.currentState?.overlay?.context;
    if (context != null) {
      _runDetached(
        checkAndShowLunaUpdate(context, manual: false),
        LunaEvent.updateCheckFailed,
      );
    }
  });
}

class LunaApp extends StatelessWidget {
  const LunaApp({super.key, this.onEnter, this.chatCompletion});

  final VoidCallback? onEnter;
  @visibleForTesting
  final LunaChatCompletion? chatCompletion;

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (BuildContext context, AppearanceConfigDto appearance, _) {
        return MaterialApp(
          title: 'Luna',
          navigatorKey: _appNavigator,
          debugShowCheckedModeBanner: false,
          theme: buildLunaTheme(accentColor: Color(appearance.accentColor)),
          builder: (_, child) => AnnotatedRegion<SystemUiOverlayStyle>(
            value: lunaDarkUiOverlayStyle,
            child: child!,
          ),
          home: LunaStartupAgreement(
            onEnter: onEnter,
            child: LunaRootRouteParallaxHost(
              child: LunaHomePage(chatCompletion: chatCompletion),
            ),
          ),
        );
      },
    );
  }
}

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
  _LunaReplyTurn(this.conversationId, this.id, {required this.useLiveApi});

  final String conversationId;
  final String id;
  final bool useLiveApi;
  int? responseStatus;
  int? responseLatencyMs;
}

class _LunaReplyFailure implements Exception {
  const _LunaReplyFailure(this.event);

  final LunaEvent event;
}

/// Centralized single-conversation-per-character chat engine hosting message
/// history, legacy multi-conversation consolidation, typing rhythm, merge-send,
/// media caching, composer drafts, and SQLite memory maintenance.
class LunaChatEngine extends ChangeNotifier {
  LunaChatEngine({this.chatCompletion, this.onToast}) {
    _historyReady = _hydratePersistedChatHistory();
    LunaRustBridge.syncHistoryBeforeMemoryRefresh = _memoryRefreshSync;
    LunaRoleChatActions.clearRoleChat = clearRoleChat;
    LunaRoleChatActions.deleteRoleChat = deleteRoleChat;
  }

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
  final ValueNotifier<LunaTopPillStatus> topPillStatus =
      ValueNotifier<LunaTopPillStatus>(LunaTopPillStatus.idle);

  late final Future<void> Function(String) _memoryRefreshSync =
      _syncHistoryForMemoryRefresh;
  late final LunaTypingRhythm _typingRhythm = LunaTypingRhythm(_setAiTyping);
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
  String? get conversationEntryMessageId => _conversationEntryMessageId;
  LunaChatMessage? get recallPreview => _recallPreview;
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
    if (state == AppLifecycleState.hidden ||
        state == AppLifecycleState.paused ||
        state == AppLifecycleState.detached) {
      unawaited(_composerDrafts.flush());
    }
    if (state == AppLifecycleState.resumed) {
      _chatPaused = false;
      _drainReplyQueue();
    } else if (state == AppLifecycleState.paused ||
        state == AppLifecycleState.detached) {
      _chatPaused = true;
      if (state == AppLifecycleState.detached && _cancelPendingReply()) {
        _emit();
        _persistChatHistory();
      } else if (_historyHydrated && !_historyLoadFailed) {
        _runDetached(LunaChatStorage.flushPending(), LunaEvent.storageFailed);
      }
    }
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

  Future<void> enterRoleChat(String cardId) async {
    if (_disposed) return;
    _openCardId = cardId;
    if (!_historyHydrated) {
      await _historyReady;
    }
    if (_disposed || _historyLoadFailed || _openCardId != cardId) return;
    final String? previousConvId = _activeConversationId;
    final String? nextConvId = conversationForCard(cardId)?.id;
    bool historyChanged = false;
    if (_activeCardId != cardId) {
      historyChanged = _cancelPendingReply();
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
    _emit();
    if (historyChanged) unawaited(_persistChatHistory());
  }

  void leaveRoleChat(String cardId, {bool fromDispose = false}) {
    if (_disposed || _openCardId != cardId) return;
    _openCardId = null;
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
    _historyHydrated = true;
    _emit();

    if (snapshot != null) {
      _memoryReconciliation = _reconcileMemory(snapshot.conversations);
      _runDetached(_backfillMemory(snapshot), LunaEvent.memoryFailed);
    }
  }

  void _stopActiveReply({bool keepTyping = false}) {
    _replyGen++;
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

  bool _looksLikeGifRequest(String text) =>
      _gifIntentRegex.hasMatch(text.trim());

  Future<LunaPickedPhoto?> _prepareReplyImage({
    required String conversationId,
    required int gen,
    required ImageGenDirectiveDto directive,
    required String cardId,
    required List<LunaChatMessage> history,
  }) async {
    _typingRhythm.waitForMedia();

    ChatImageInput? referenceImage;
    if (directive.useImg2Img) {
      final int recentFloor = math.max(0, history.length - 8);
      LunaPickedPhoto? targetPhoto;
      for (int i = history.length - 1; i >= recentFloor; i--) {
        final LunaChatMessage m = history[i];
        if (m.isUser && m.photos.isNotEmpty) {
          targetPhoto = m.photos.last;
          break;
        }
      }
      if (targetPhoto == null) {
        for (int i = history.length - 1; i >= recentFloor; i--) {
          final LunaChatMessage m = history[i];
          if (m.photos.isNotEmpty) {
            targetPhoto = m.photos.last;
            break;
          }
        }
      }
      if (targetPhoto == null) {
        for (int i = recentFloor - 1; i >= 0; i--) {
          final LunaChatMessage m = history[i];
          if (m.isUser && m.photos.isNotEmpty) {
            targetPhoto = m.photos.last;
            break;
          }
        }
      }
      if (targetPhoto != null) {
        final LunaEncodedPhoto? encoded = await _loadEncodedPhoto(targetPhoto);
        if (encoded != null) {
          referenceImage = ChatImageInput(
            mimeType: encoded.mimeType,
            base64Data: encoded.base64Data,
          );
        }
      }
    }

    if (!_isCurrentReply(conversationId, gen)) return null;
    final result = await LunaRustBridge.generateImage(
      cardId: cardId,
      prompt: directive.prompt,
      isGif: directive.isGif,
      referenceImage: referenceImage,
    );
    if (!_isCurrentReply(conversationId, gen)) return null;
    if (result == null || !result.ok) {
      throw const _LunaReplyFailure(LunaEvent.imageFailed);
    }
    final savedPhoto = await LunaPhotoPicker.saveGeneratedMedia(
      base64Data: result.base64Data,
      mimeType: result.mimeType,
      isSpriteSheetForGif: result.isSpriteSheetForGif,
    );
    if (!_isCurrentReply(conversationId, gen)) return null;
    if (savedPhoto == null) {
      throw const _LunaReplyFailure(LunaEvent.mediaSaveFailed);
    }
    try {
      final photos = await LunaChatStorage.persistConversationPhotos(
        conversationId: conversationId,
        photos: [savedPhoto],
      );
      return photos.single;
    } on FileSystemException {
      throw const _LunaReplyFailure(LunaEvent.mediaSaveFailed);
    }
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

  void _saveReplyMessages(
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
    _persistChatHistory();
  }

  Future<void> _deliverReplySegments({
    required _LunaReplyTurn turn,
    required int gen,
  }) async {
    final conversationId = turn.conversationId;
    final staged = _messagesByConversation[conversationId]!
        .where((message) => !message.isUser && message.replyTurnId == turn.id)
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
      _typingRhythm.bubbleDelivered();
      final sentAt = DateTime.now();
      final sentAtMs = sentAt.millisecondsSinceEpoch;
      final current = [..._messagesByConversation[conversationId]!];
      final index = current.indexWhere((entry) => entry.id == message.id);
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
        _saveReplyMessages(conversationId, current);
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
      singleUserMessageId: currentBubbles == 1 ? currentMessageId : null,
      consecutiveReactions: consecutiveReactions,
      lastRecallAtMs: lastRecall,
      userTurnsSinceRecall: currentHasPhotos ? null : turnsSinceRecall,
    );
  }

  void _removeCachedPhoto((String, int) key) {
    final removed = _encodedPhotoCache.remove(key);
    if (removed != null) {
      _encodedPhotoCacheBytes -= removed.fold<int>(
        0,
        (bytes, photo) => bytes + photo.base64Data.length,
      );
    }
  }

  Future<LunaEncodedPhoto?> _loadEncodedPhoto(LunaPickedPhoto photo) async =>
      (await _loadPhotoEncoding(photo, 0)).firstOrNull;

  Future<List<LunaEncodedPhoto>> _loadPhotoEncoding(
    LunaPickedPhoto photo,
    int sliceCount,
  ) async {
    final key = (photo.path, sliceCount);
    final cached = _encodedPhotoCache.remove(key);
    if (cached != null) {
      _encodedPhotoCache[key] = cached;
      return cached;
    }
    final int gen = _replyGen;
    final encoded = sliceCount != 0
        ? await LunaPhotoPicker.encodePhotoSlicesForVision(photo, sliceCount)
        : [?await LunaPhotoPicker.encodePhotoForVision(photo)];
    if (encoded.isEmpty || _disposed || gen != _replyGen) return encoded;

    final bytes = encoded.fold<int>(
      0,
      (total, image) => total + image.base64Data.length,
    );
    if (bytes <= _encodedPhotoCacheBudget) {
      _removeCachedPhoto(key);
      while (_encodedPhotoCacheBytes + bytes > _encodedPhotoCacheBudget) {
        _removeCachedPhoto(_encodedPhotoCache.keys.first);
      }
      _encodedPhotoCache[key] = encoded;
      _encodedPhotoCacheBytes += bytes;
    }
    return encoded;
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
    if (shownTurns.contains(active.id)) return const <String>{};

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
          final throughUser = history.take(owner + 1);
          final first = history.indexWhere(
            (message) => message.isUser && message.replyTurnId == turn.id,
          );
          final previous = history
              .take(first)
              .where((message) => !message.replyDeferred)
              .lastOrNull;
          final timeContext = ChatTimeContextDto(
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
    }
    _drainReplyQueue();
  }

  Future<void> _dispatchLiveCompletion({
    required _LunaReplyTurn turn,
    required int gen,
    required CharacterCardDto card,
    required int? requestId,
    required ChatTimeContextDto timeContext,
    required List<LunaChatMessage> allMessages,
  }) async {
    final conversationId = turn.conversationId;
    _typingRhythm.begin(readCharacters: allMessages.last.text.runes.length);
    final int retainedStart = await _memoryPromptStart(
      conversationId,
      card.id,
      allMessages,
    );
    if (!_isCurrentReply(conversationId, gen)) return;
    final startIdx = math.min(
      retainedStart,
      allMessages.indexWhere((message) => message.replyTurnId == turn.id),
    );
    final List<LunaChatMessage> window = allMessages.sublist(startIdx);

    final encodedByMessageId = await encodeVisionWindow(
      window.reversed
          .where((message) => message.isUser && !message.isRecalled)
          .expand(
            (message) =>
                message.photos.map((photo) => MapEntry(message.id, photo)),
          ),
      loadPhoto: _loadEncodedPhoto,
      loadSlices: _loadPhotoEncoding,
      isCurrent: () => !_disposed && gen == _replyGen,
    );

    if (!_isCurrentReply(conversationId, gen)) return;

    final List<ChatTurnInput> turns = <ChatTurnInput>[];
    final quoteSourceIndices =
        window.any((message) => message.replyToMessageId != null)
        ? {
            for (final (index, message) in allMessages.indexed)
              message.id: index,
          }
        : null;
    int previousTextBytes = 0;
    for (final (windowIndex, msg) in window.indexed) {
      if (msg.isUser && msg.isRecalled) continue;
      final String role = msg.isUser ? 'user' : 'assistant';
      final images = <ChatImageInput>[
        for (final image in encodedByMessageId[msg.id] ?? const [])
          ChatImageInput(
            mimeType: image.mimeType,
            base64Data: image.base64Data,
          ),
      ];
      final bool previousTurnIsSameRole =
          turns.isNotEmpty && turns.last.role == role;
      final String body = LunaDirectiveSanitizer.buildHistoryTurnBody(
        isUser: msg.isUser,
        rawText: msg.text,
        recalledText: msg.recall?.text,
        hasPhotos: msg.photos.isNotEmpty,
        hasEncodedImages: images.isNotEmpty,
        previousTurnIsSameRole: previousTurnIsSameRole,
      );
      final isAssistantPhoto =
          previousTurnIsSameRole && !msg.isUser && msg.hasPhotos;
      if (body.isEmpty && images.isEmpty && !isAssistantPhoto) continue;
      final previous = previousTurnIsSameRole ? turns.removeLast() : null;
      final String previousText = previous?.content ?? '';
      final String mergedText = previousText.isEmpty
          ? body
          : (body.isEmpty ? previousText : '$previousText\n$body');
      final int mergedTextBytes =
          (previous == null ? 0 : previousTextBytes) +
          (previousText.isNotEmpty && body.isNotEmpty ? 1 : 0) +
          utf8.encode(body).length;
      previousTextBytes = mergedTextBytes;
      final List<ChatImageInput> mergedImages = previous == null
          ? images
          : [...previous.images, ...images];
      final int? sourceIndex = quoteSourceIndices?[msg.replyToMessageId];
      final source = sourceIndex != null && sourceIndex < startIdx + windowIndex
          ? allMessages[sourceIndex]
          : null;
      final quote = !msg.isRecalled && msg.replyToMessageId != null
          ? ReplyQuoteInput(
              afterBytes: mergedTextBytes,
              source: switch (source) {
                null => ReplyQuoteSource.unavailable,
                _ when source.isRecalled => ReplyQuoteSource.recalled,
                _ when source.isUser => ReplyQuoteSource.user,
                _ => ReplyQuoteSource.assistant,
              },
              text: source?.isRecalled == false ? source!.text : '',
              imageCount: source?.isRecalled == false
                  ? source!.photos.length
                  : 0,
            )
          : null;
      final target = msg.isUser && (msg.hasText || images.isNotEmpty)
          ? ReplyTargetInput(
              messageId: msg.id,
              afterBytes: mergedTextBytes,
              photoIndex: msg.hasText
                  ? null
                  : (previous?.images.length ?? 0) + 1,
            )
          : null;
      final messageTimes = previous?.messageTimes ?? <ChatMessageTimeInput>[];
      messageTimes.add(
        ChatMessageTimeInput(
          afterBytes: mergedTextBytes,
          sentAt: _messageTime(msg),
        ),
      );
      turns.add(
        ChatTurnInput(
          role: role,
          content: mergedText,
          images: mergedImages,
          messageTimes: messageTimes,
          replyQuotes: quote == null
              ? previous?.replyQuotes
              : [...?previous?.replyQuotes, quote],
          replyTargets: target == null
              ? previous?.replyTargets
              : [...?previous?.replyTargets, target],
        ),
      );
    }

    final String latestUserTurnText =
        turns.isNotEmpty && turns.last.role == 'user'
        ? turns.last.content
        : allMessages.last.text;

    final interactionContext = _replyInteractionContext(allMessages, turn);
    final interjectedDuring = {
      for (final message in allMessages)
        if (message.replyTurnId == turn.id) ?message.interjectedDuringReplyId,
    };
    final hasCompletedInterjection =
        interjectedDuring.isNotEmpty &&
        window.any(
          (message) =>
              !message.isUser &&
              message.replyTurnId == null &&
              interjectedDuring.contains(message.replyGroupId),
        );
    final complete = chatCompletion ?? LunaRustBridge.sendLiveChatMessage;
    final live = await complete(
      messages: turns,
      conversationId: conversationId,
      retainedStart: startIdx,
      interactionContext: interactionContext,
      cardId: card.id,
      requestId: requestId,
      timeContext: timeContext,
      systemPromptOverride: hasCompletedInterjection
          ? _interjectionContext
          : null,
    );

    if (!_isCurrentReply(conversationId, gen)) return;

    if (live == null) {
      throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
    }
    turn.responseStatus = live.statusCode;
    turn.responseLatencyMs = live.latencyMs;
    if (!live.ok) {
      throw _LunaReplyFailure(
        LunaDiagnostics.chatFailureFor(live.statusCode, live.errorMessage),
      );
    }
    _typingRhythm.apply(live.typingRhythm);

    ImageGenDirectiveDto? imageDirective = live.imageGenRequest;
    final bool userAskedForGif = _looksLikeGifRequest(latestUserTurnText);
    if (LunaRustBridge.isImageProviderReadyFor(card.id)) {
      if (imageDirective != null && userAskedForGif && !imageDirective.isGif) {
        imageDirective = ImageGenDirectiveDto(
          prompt: imageDirective.prompt,
          isGif: true,
          useImg2Img: imageDirective.useImg2Img,
        );
      } else if (imageDirective == null && userAskedForGif) {
        final String cardHint = card.description.trim();
        final String fallbackPrompt =
            'Cute expressive character animation, ${cardHint.isNotEmpty ? '$cardHint, ' : ''}'
            'user request: ${latestUserTurnText.trim()}, warm aesthetic lighting';
        imageDirective = ImageGenDirectiveDto(
          prompt: fallbackPrompt,
          isGif: true,
          useImg2Img: allMessages.last.photos.isNotEmpty,
        );
      }
    }
    final bool hasImageTask =
        imageDirective != null &&
        LunaRustBridge.isImageProviderReadyFor(card.id);
    final cleanedPostImage = live.postImageSegments
        .map(LunaDirectiveSanitizer.sanitizeAssistantVisibleText)
        .toList(growable: false);
    final rawSegments = live.segments.isNotEmpty
        ? live.segments
        : (cleanedPostImage.every((text) => text.isEmpty) &&
                  live.replyText.trim().isNotEmpty
              ? [live.replyText]
              : const <String>[]);
    final cleanedSegments = rawSegments
        .map(LunaDirectiveSanitizer.sanitizeAssistantVisibleText)
        .toList(growable: false);
    final singleUserMessageId = interactionContext.singleUserMessageId;
    final quoteIds = <int?, String>{};
    final textSegmentCount = cleanedSegments.length + cleanedPostImage.length;
    if (live.segmentQuotes case final quotes?) {
      for (final quote in quotes) {
        final index = quote.segmentIndex;
        if (quote.messageId != singleUserMessageId &&
            (index == null || (index >= 0 && index < textSegmentCount))) {
          quoteIds.putIfAbsent(index, () => quote.messageId);
        }
      }
    } else if (live.replyToMessageId case final legacyId?
        when legacyId != singleUserMessageId) {
      final firstText = cleanedSegments.indexWhere((text) => text.isNotEmpty);
      if (firstText >= 0) {
        quoteIds[firstText] = legacyId;
      } else if (hasImageTask) {
        quoteIds[null] = legacyId;
      } else {
        final firstPost = cleanedPostImage.indexWhere(
          (text) => text.isNotEmpty,
        );
        if (firstPost >= 0) {
          quoteIds[cleanedSegments.length + firstPost] = legacyId;
        }
      }
    }
    final postImageSegments = [
      for (final (index, text) in cleanedPostImage.indexed)
        if (text.isNotEmpty)
          (text: text, quoteId: quoteIds[cleanedSegments.length + index]),
    ];
    final segments = [
      for (final (index, text) in cleanedSegments.indexed)
        if (text.isNotEmpty) (text: text, quoteId: quoteIds[index]),
      if (!hasImageTask) ...postImageSegments,
    ];
    RecallDirectiveDto? recall;
    if (live.recallDirective case final plan? when !hasImageTask) {
      final draft = LunaDirectiveSanitizer.sanitizeAssistantVisibleText(
        plan.draft,
      );
      final before = plan.precedingSegments;
      if (draft.isNotEmpty &&
          before < cleanedSegments.length &&
          cleanedSegments.skip(before).any((s) => s.isNotEmpty)) {
        recall = RecallDirectiveDto(
          draft: draft,
          precedingSegments: cleanedSegments
              .take(before)
              .where((s) => s.isNotEmpty)
              .length,
        );
      }
    }
    if (live.silentCompletion && segments.isEmpty && !hasImageTask) return;

    final reaction = recall == null ? live.reactionEmoji : null;
    Future<bool>? reactionLead;
    if (reaction != null) {
      final readingMs = 500 + _interactionRandom.nextInt(601);
      final remainingMs = readingMs - live.latencyMs;
      if (remainingMs > 0 &&
          !await _waitForReplySegment(conversationId, gen, remainingMs)) {
        return;
      }
      if (segments.isNotEmpty || hasImageTask) {
        _previewReplyReaction(turn, reaction);
        reactionLead = _waitForReplySegment(
          conversationId,
          gen,
          _reactionLeadMs,
        );
      }
    }

    LunaPickedPhoto? photo;
    if (hasImageTask) {
      photo = await _prepareReplyImage(
        conversationId: conversationId,
        gen: gen,
        directive: imageDirective,
        cardId: card.id,
        history: allMessages,
      );
      if (!_isCurrentReply(conversationId, gen)) return;
      LunaDiagnostics.record(LunaEvent.imageReady);
    }
    _stageReply(
      turn,
      segments,
      recall: recall,
      imageQuoteId: quoteIds[null],
      reactionEmoji: reaction,
      photo: photo,
      postImageSegments: hasImageTask ? postImageSegments : const [],
    );
    if (reactionLead != null) await reactionLead;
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

    _enqueueReply(turn, mergeSends: true, replacesActive: replaced.isNotEmpty);
    return true;
  }

  @override
  void dispose() {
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
    topPillStatus.dispose();
    super.dispose();
  }
}

/// Root 3-tab shell hosting:
/// - Tab 0 (`Luna`): WeChat-style character message list
/// - Tab 1 (`朋友圈`): Reserved moments screen
/// - Tab 2 (`我`): Global settings & management hub
/// Floating above all tabs is [LunaFloatingNavigationDock].
class LunaHomePage extends StatefulWidget {
  const LunaHomePage({super.key, this.chatCompletion});

  @visibleForTesting
  final LunaChatCompletion? chatCompletion;

  static const Key tabLunaKey = Key('luna_tab_luna');
  static const Key tabMomentsKey = Key('luna_tab_moments');
  static const Key tabMeKey = Key('luna_tab_me');

  @override
  State<LunaHomePage> createState() => _LunaHomePageState();
}

class _LunaHomePageState extends State<LunaHomePage>
    with TickerProviderStateMixin, WidgetsBindingObserver {
  static const int _tabCount = 3;
  static const Duration _tabFadeInDuration = Duration(milliseconds: 260);
  static const Duration _tabFadeOutDuration = Duration(milliseconds: 210);

  late final LunaChatEngine _engine;
  late final List<AnimationController> _tabOpacities;
  int _selectedTab = 0;
  bool _creatingRole = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _engine = LunaChatEngine(
      chatCompletion: widget.chatCompletion,
      onToast: (message, {bool isError = false}) {
        if (mounted) showLunaToast(context, message, isError: isError);
      },
    );
    _tabOpacities = List<AnimationController>.generate(
      _tabCount,
      (int i) => AnimationController(
        vsync: this,
        value: i == _selectedTab ? 1.0 : 0.0,
        duration: _tabFadeInDuration,
        reverseDuration: _tabFadeOutDuration,
      ),
      growable: false,
    );
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    for (final AnimationController controller in _tabOpacities) {
      controller.dispose();
    }
    _engine.dispose();
    super.dispose();
  }

  @override
  void didHaveMemoryPressure() {
    _engine.handleMemoryPressure();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    _engine.handleLifecycleState(state);
  }

  void _selectTab(int nextIndex) {
    if (nextIndex == _selectedTab || nextIndex < 0 || nextIndex >= _tabCount) {
      return;
    }
    FocusManager.instance.primaryFocus?.unfocus();
    final bool disable = MediaQuery.disableAnimationsOf(context);
    setState(() => _selectedTab = nextIndex);
    for (int i = 0; i < _tabCount; i++) {
      final AnimationController ctrl = _tabOpacities[i];
      if (disable) {
        ctrl.value = i == nextIndex ? 1.0 : 0.0;
      } else if (i == nextIndex) {
        ctrl.animateTo(1.0, curve: Curves.easeOutCubic);
      } else {
        ctrl.animateTo(0.0, curve: Curves.easeInOutCubic);
      }
    }
  }

  void _openRoleChat(String cardId) {
    FocusManager.instance.primaryFocus?.unfocus();
    unawaited(_engine.enterRoleChat(cardId));
    Navigator.of(context).push<void>(
      LunaGlassPageRoute<void>(
        builder: (_) => LunaChatScreen(cardId: cardId, engine: _engine),
      ),
    );
  }

  Future<void> _createRole() async {
    if (_creatingRole) return;
    setState(() => _creatingRole = true);
    try {
      final bool? created = await Navigator.of(context).push<bool>(
        LunaGlassPageRoute<bool>(
          builder: (_) => const PersonaScreen(isCreating: true),
        ),
      );
      if (created == true && mounted) {
        showLunaToast(context, '已添加角色', anchor: LunaToastAnchor.floating);
      }
    } catch (_) {
      if (mounted) showLunaToast(context, '无法添加角色', isError: true);
    } finally {
      if (mounted) setState(() => _creatingRole = false);
    }
  }

  Future<void> _deleteRole(String cardId) async {
    try {
      await _engine.deleteRoleChat(cardId);
      await LunaRustBridge.deleteCharacterCardEntry(cardId);
      if (mounted) {
        showLunaToast(
          context,
          '已删除角色',
          isDestructive: true,
          anchor: LunaToastAnchor.floating,
        );
      }
    } catch (_) {
      if (mounted) {
        showLunaToast(
          context,
          '删除角色失败',
          isError: true,
          anchor: LunaToastAnchor.floating,
        );
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final List<LunaDockDestination> destinations = <LunaDockDestination>[
      LunaDockDestination(
        key: LunaHomePage.tabLunaKey,
        label: 'Luna',
        icon: (color, selected) =>
            LunaGlyph.chatTab(size: 22.5, color: color, filled: selected),
      ),
      LunaDockDestination(
        key: LunaHomePage.tabMomentsKey,
        label: '朋友圈',
        icon: (color, selected) =>
            LunaGlyph.momentsTab(size: 22.5, color: color, filled: selected),
      ),
      LunaDockDestination(
        key: LunaHomePage.tabMeKey,
        label: '我',
        icon: (color, selected) =>
            LunaGlyph.meTab(size: 22.5, color: color, filled: selected),
      ),
    ];

    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (context, appearance, _) {
        final bool onChatBackdrop = _selectedTab == 0;
        final String bgImagePath = onChatBackdrop
            ? appearance.chatBgImagePath
            : appearance.settingsBgImagePath;
        final Color dockBackdropColor = Color(
          onChatBackdrop ? appearance.chatBgColor : appearance.settingsBgColor,
        );

        final List<Widget> tabPages = <Widget>[
          ListenableBuilder(
            listenable: _engine,
            builder: (context, _) => LunaChatListScreen(
              conversations: _engine.conversations,
              messagesByConversation: _engine.messagesByConversation,
              draftPreviewFor: _engine.draftPreviewForCard,
              onOpenRole: _openRoleChat,
              onCreateRole: _createRole,
              onTogglePinRole: _engine.togglePinRole,
              onClearRoleChat: (cardId) async {
                await _engine.clearRoleChat(cardId);
                if (context.mounted) {
                  showLunaToast(
                    context,
                    '已清空聊天记录',
                    anchor: LunaToastAnchor.floating,
                  );
                }
              },
              onDeleteRole: _deleteRole,
            ),
          ),
          const MomentsScreen(),
          const SettingsScreen(embeddedInTab: true),
        ];

        return Scaffold(
          backgroundColor: dockBackdropColor,
          resizeToAvoidBottomInset: false,
          body: Stack(
            fit: StackFit.expand,
            children: <Widget>[
              Positioned.fill(
                child: AnimatedContainer(
                  duration: const Duration(milliseconds: 240),
                  curve: Curves.easeOutCubic,
                  color: dockBackdropColor,
                ),
              ),
              for (int i = 0; i < _tabCount; i++)
                _LunaCrossFadeTabSlot(
                  key: ValueKey<int>(i),
                  active: i == _selectedTab,
                  animation: _tabOpacities[i],
                  child: tabPages[i],
                ),
              Positioned(
                left: 0.0,
                right: 0.0,
                bottom: 0.0,
                child: LunaBackdropStyle(
                  solidColor: bgImagePath.isNotEmpty ? null : dockBackdropColor,
                  adaptiveGlass: true,
                  child: LunaFloatingNavigationDock(
                    destinations: destinations,
                    selectedIndex: _selectedTab,
                    accentColor: Color(appearance.accentColor),
                    onSelected: _selectTab,
                  ),
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}

/// Persistent tab viewport slot that smoothly cross-fades (opacity + gentle
/// depth scale) between tabs while keeping each tab's state & scroll offset
/// alive and taking zero hit-test or ticker cost once fully hidden.
class _LunaCrossFadeTabSlot extends StatelessWidget {
  const _LunaCrossFadeTabSlot({
    super.key,
    required this.active,
    required this.animation,
    required this.child,
  });

  final bool active;
  final Animation<double> animation;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: animation,
      child: RepaintBoundary(child: child),
      builder: (context, cachedChild) {
        final double v = animation.value.clamp(0.0, 1.0);
        final bool hidden = !active && v <= 0.004;
        return Offstage(
          offstage: hidden,
          child: TickerMode(
            enabled: !hidden,
            child: IgnorePointer(
              ignoring: !active,
              child: ExcludeSemantics(
                excluding: !active,
                child: Opacity(opacity: v, child: cachedChild),
              ),
            ),
          ),
        );
      },
    );
  }
}

/// Dedicated single-role continuous chat screen pushed via [LunaGlassPageRoute].
/// Top bar: back button (`←`), Liquid Glass character name/typing pill, and
/// role settings gear (`⚙`). Zero sidebar drawer or "new chat" concept.
class LunaChatScreen extends StatefulWidget {
  const LunaChatScreen({super.key, required this.cardId, required this.engine});

  final String cardId;
  final LunaChatEngine engine;

  static const Key screenKey = Key('luna_chat_screen');
  static const Key backButtonKey = Key('luna_chat_back_button');
  static const Key topCenterCapsuleKey = Key('luna_top_center_capsule');
  static const Key settingsButtonKey = Key('luna_chat_settings_button');

  @override
  State<LunaChatScreen> createState() => _LunaChatScreenState();
}

class _LunaChatScreenState extends State<LunaChatScreen> {
  static const double _topButtonSize = 46.0;
  static const double _topHorizontalInset = 16.0;
  static const double _topVerticalOffset = 10.0;

  final GlobalKey<LiquidGlassInputBarState> _inputBarKey =
      GlobalKey<LiquidGlassInputBarState>();
  final TextEditingController _composerController = TextEditingController();
  final ValueNotifier<double> _inputBarVisibleHeight = ValueNotifier<double>(
    56.0,
  );

  String? _composerScope;
  bool _editedBeforeRestore = false;
  bool _isPhotoMenuOpen = false;
  bool _leftChat = false;

  LunaComposerDrafts get _composerDrafts => widget.engine.composerDrafts;
  LunaComposerDraft? get _composerDraft =>
      _composerScope == null ? null : _composerDrafts[_composerScope!];
  List<LunaPickedPhoto> get _composerPhotos =>
      _composerDraft?.photos ?? const <LunaPickedPhoto>[];

  @override
  void initState() {
    super.initState();
    widget.engine.addListener(_handleEngineChanged);
    LunaRustBridge.personaLibrary.addListener(_handlePersonaLibraryChanged);
    if (widget.engine.historyHydrated) {
      _activateComposerScope();
    }
  }

  @override
  void dispose() {
    LunaRustBridge.personaLibrary.removeListener(_handlePersonaLibraryChanged);
    widget.engine.removeListener(_handleEngineChanged);
    if (!_leftChat) {
      widget.engine.leaveRoleChat(widget.cardId, fromDispose: true);
    }
    _composerController.dispose();
    _inputBarVisibleHeight.dispose();
    super.dispose();
  }

  void _handlePersonaLibraryChanged() {
    if (!mounted) return;
    if (LunaRustBridge.characterCard(widget.cardId) == null) {
      final nav = Navigator.maybeOf(context);
      if (nav != null && nav.canPop()) {
        nav.maybePop();
      }
    }
  }

  void _handleEngineChanged() {
    if (!mounted) return;
    if (widget.engine.historyHydrated) {
      final String targetScope = widget.engine.composerScopeForCard(
        widget.cardId,
      );
      if (_composerScope != targetScope) {
        _activateComposerScope(
          keepText: _composerScope == null && _editedBeforeRestore,
        );
      }
    }
    setState(() {});
  }

  void _activateComposerScope({bool keepText = false}) {
    final String scope = widget.engine.composerScopeForCard(widget.cardId);
    if (_composerScope == scope) return;
    unawaited(_composerDrafts.flush());
    _composerScope = scope;
    _inputBarKey.currentState?.closeMenu();
    final LunaComposerDraft? draft = _composerDraft;
    if (keepText) {
      _updateComposer(draft?.quoteId, _composerPhotos);
      unawaited(_composerDrafts.flush());
    } else {
      final String text = draft?.text ?? '';
      _composerController.value = TextEditingValue(
        text: text,
        selection: TextSelection.collapsed(offset: text.length),
      );
    }
  }

  void _updateComposer(String? quoteId, List<LunaPickedPhoto> photos) {
    if (_composerScope case final scope?) {
      _composerDrafts.update(
        scope,
        text: _composerController.text,
        quoteId: quoteId,
        photos: photos,
      );
    }
  }

  void _handleComposerTextChanged(String text) {
    if (_composerScope == null) _editedBeforeRestore = true;
    _updateComposer(_composerDraft?.quoteId, _composerPhotos);
    widget.engine.updateMergeTyping(text);
  }

  void _handleInputBarHeightChanged(double height) {
    if ((_inputBarVisibleHeight.value - height).abs() > 0.5) {
      _inputBarVisibleHeight.value = height;
    }
  }

  void _dismissCanvasFocusAndMenu() {
    FocusManager.instance.primaryFocus?.unfocus();
    _inputBarKey.currentState?.closeMenu();
  }

  void _quoteMessage(String id) {
    if (widget.engine.quoteSourceFor(widget.cardId, id) == null) return;
    _inputBarKey.currentState?.closeMenu();
    if (_composerDraft?.quoteId != id) {
      setState(() => _updateComposer(id, _composerPhotos));
    }
    _inputBarKey.currentState?.focusComposer();
  }

  void _cancelQuote() {
    if (_composerDraft?.quoteId == null) return;
    setState(() => _updateComposer(null, _composerPhotos));
    unawaited(_composerDrafts.flush());
  }

  Future<void> _attachComposerPhoto() async {
    final String? scope = _composerScope;
    if (scope == null) return;
    await widget.engine.attachComposerPhoto(scope);
  }

  void _removeComposerPhoto(LunaPickedPhoto photo) {
    setState(
      () => _updateComposer(_composerDraft?.quoteId, [
        for (final current in _composerPhotos)
          if (current != photo) current,
      ]),
    );
    unawaited(_composerDrafts.flush());
  }

  void _clearComposer() {
    if (_composerScope case final scope?) {
      widget.engine.cancelComposerPhotoPick(scope);
    }
    _composerController.clear();
    setState(() => _updateComposer(null, const []));
    widget.engine.updateMergeTyping('');
    unawaited(_composerDrafts.flush());
  }

  bool _handleSend(LunaOutgoingMessage message) {
    final String? scope = _composerScope;
    if (!widget.engine.historyHydrated ||
        widget.engine.historyLoadFailed ||
        scope == null) {
      return false;
    }
    final photos = _composerPhotos;
    final quoteId = _composerDraft?.quoteId;
    final ok = widget.engine.sendMessage(
      cardId: widget.cardId,
      scope: scope,
      message: message,
      photos: photos,
      quoteId: quoteId,
    );
    if (!ok) return false;
    widget.engine.cancelComposerPhotoPick(scope);
    _composerController.clear();
    _activateComposerScope();
    return true;
  }

  void _openRoleSettings() {
    unawaited(_composerDrafts.flush());
    _dismissCanvasFocusAndMenu();
    Navigator.of(context).push<void>(
      LunaGlassPageRoute<void>(
        builder: (_) => RoleSettingsScreen(
          cardId: widget.cardId,
          onClearChat: () async {
            await widget.engine.clearRoleChat(widget.cardId);
            if (mounted) {
              _composerController.clear();
              _activateComposerScope();
            }
          },
        ),
      ),
    );
  }

  void _handleBackInvoked(bool didPop, Object? _) {
    if (didPop) {
      _leftChat = true;
      widget.engine.leaveRoleChat(widget.cardId);
      return;
    }
    if (_isPhotoMenuOpen) {
      _inputBarKey.currentState?.closeMenu();
    }
  }

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safePadding = MediaQuery.paddingOf(context);
    final double topButtonTop = safePadding.top + _topVerticalOffset;
    final conv = widget.engine.conversationForCard(widget.cardId);
    final feedMessages = widget.engine.visibleMessagesForCard(widget.cardId);
    final replySource = widget.engine.quoteSourceFor(
      widget.cardId,
      _composerDraft?.quoteId,
    );
    final preview = widget.engine.recallPreview;

    return PopScope<Object?>(
      canPop: !_isPhotoMenuOpen,
      onPopInvokedWithResult: _handleBackInvoked,
      child: Scaffold(
        key: LunaChatScreen.screenKey,
        backgroundColor: LunaColors.pureBlack,
        resizeToAvoidBottomInset: false,
        body: LunaPageBackdrop(
          isChat: true,
          adaptiveGlass: true,
          child: Builder(
            builder: (context) {
              final Color glassInk = LunaBackdropStyle.glassForegroundOf(
                context,
              );
              return Stack(
                children: <Widget>[
                  // 1. Continuous conversation feed for this character
                  Positioned.fill(
                    child: RepaintBoundary(
                      child: GestureDetector(
                        behavior: HitTestBehavior.translucent,
                        onTap: _dismissCanvasFocusAndMenu,
                        child: _ConversationDisplayName(
                          cardId: widget.cardId,
                          builder: (context, name) => LunaChatFeed(
                            conversationId: conv?.id,
                            conversationEntryMessageId:
                                widget.engine.conversationEntryMessageId,
                            characterDisplayName: name,
                            messages: feedMessages,
                            pendingRecallMessageId: preview?.id,
                            onReply: _quoteMessage,
                            onRetry: conv == null
                                ? null
                                : (id) => widget.engine.retryReply(
                                    widget.cardId,
                                    id,
                                  ),
                            replyPreviewVisible: replySource != null,
                            inputBarHeightListenable: _inputBarVisibleHeight,
                            suppressNextEntranceAnimation:
                                widget.engine.restoredFeed,
                          ),
                        ),
                      ),
                    ),
                  ),

                  // 2. Floating Liquid Glass input bar
                  Positioned(
                    left: 0.0,
                    right: 0.0,
                    bottom: 0.0,
                    child: Align(
                      alignment: Alignment.bottomCenter,
                      child: _KeyboardAwareInputBarSlot(
                        child: ConstrainedBox(
                          constraints: const BoxConstraints(maxWidth: 560.0),
                          child: LiquidGlassInputBar(
                            key: _inputBarKey,
                            controller: _composerController,
                            onChanged: _handleComposerTextChanged,
                            onSubmit:
                                widget.engine.historyHydrated &&
                                    !widget.engine.historyLoadFailed
                                ? _handleSend
                                : null,
                            photos: _composerPhotos,
                            onAttachPhoto: _attachComposerPhoto,
                            onRemovePhoto: _removeComposerPhoto,
                            onClearDraft: _composerScope == null
                                ? null
                                : _clearComposer,
                            replySource: replySource,
                            onCancelReply: _cancelQuote,
                            onMenuOpenChanged: (open) {
                              if (_isPhotoMenuOpen != open) {
                                setState(() => _isPhotoMenuOpen = open);
                              }
                            },
                            onVisibleHeightChanged:
                                _handleInputBarHeightChanged,
                          ),
                        ),
                      ),
                    ),
                  ),

                  // 3. Top-left circular Liquid Glass back button (`←`)
                  Positioned(
                    left: _topHorizontalInset,
                    top: topButtonTop,
                    child: LiquidGlassCircleButton(
                      key: LunaChatScreen.backButtonKey,
                      size: _topButtonSize,
                      rimIntensity: 0.72,
                      bodyAlpha: 0.36,
                      motion: LiquidButtonMotion.dropletSquish,
                      semanticsLabel: '返回',
                      onTap: () {
                        _dismissCanvasFocusAndMenu();
                        Navigator.of(context).pop();
                      },
                      child: LunaGlyph.backArrow(size: 20.0, color: glassInk),
                    ),
                  ),

                  // 4. Top-center Dynamic Liquid Glass status capsule
                  Positioned(
                    left: 0.0,
                    right: 0.0,
                    top: topButtonTop + 1.0,
                    child: Center(
                      child: _ConversationDisplayName(
                        cardId: widget.cardId,
                        builder: (context, name) {
                          return ValueListenableBuilder<AppearanceConfigDto>(
                            valueListenable: LunaRustBridge.appearanceConfig,
                            builder:
                                (
                                  BuildContext context,
                                  AppearanceConfigDto appearance,
                                  _,
                                ) {
                                  final double screenW = MediaQuery.sizeOf(
                                    context,
                                  ).width;
                                  final double maxPillW = (screenW - 144.0)
                                      .clamp(164.0, 264.0);
                                  return ValueListenableBuilder<
                                    LunaTopPillStatus
                                  >(
                                    valueListenable:
                                        widget.engine.topPillStatus,
                                    builder: (context, status, _) =>
                                        LunaTopStatusLiquidPill(
                                          key: LunaChatScreen
                                              .topCenterCapsuleKey,
                                          displayName: name,
                                          isTyping:
                                              status != LunaTopPillStatus.idle,
                                          status: status,
                                          accentColor: Color(
                                            appearance.accentColor,
                                          ),
                                          height: 44.0,
                                          minWidth: 96.0,
                                          maxWidth: maxPillW,
                                        ),
                                  );
                                },
                          );
                        },
                      ),
                    ),
                  ),

                  // 5. Top-right circular Liquid Glass role settings button (`⚙`)
                  Positioned(
                    right: _topHorizontalInset,
                    top: topButtonTop,
                    child: LiquidGlassCircleButton(
                      key: LunaChatScreen.settingsButtonKey,
                      size: _topButtonSize,
                      rimIntensity: 0.72,
                      bodyAlpha: 0.36,
                      motion: LiquidButtonMotion.composeJelly,
                      semanticsLabel: '角色设置',
                      onTap: _openRoleSettings,
                      child: LunaGlyph.settingsGear(
                        size: 20.0,
                        color: glassInk,
                      ),
                    ),
                  ),
                ],
              );
            },
          ),
        ),
      ),
    );
  }
}

class _ConversationDisplayName extends StatefulWidget {
  const _ConversationDisplayName({required this.cardId, required this.builder});

  final String? cardId;
  final Widget Function(BuildContext, String) builder;

  @override
  State<_ConversationDisplayName> createState() =>
      _ConversationDisplayNameState();
}

class _ConversationDisplayNameState extends State<_ConversationDisplayName> {
  late String _name = LunaRustBridge.displayNameFor(widget.cardId);

  @override
  void initState() {
    super.initState();
    LunaRustBridge.personaLibrary.addListener(_handlePersonaChanged);
  }

  @override
  void didUpdateWidget(covariant _ConversationDisplayName oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.cardId != widget.cardId) {
      _name = LunaRustBridge.displayNameFor(widget.cardId);
    }
  }

  void _handlePersonaChanged() {
    final name = LunaRustBridge.displayNameFor(widget.cardId);
    if (name != _name) setState(() => _name = name);
  }

  @override
  void dispose() {
    LunaRustBridge.personaLibrary.removeListener(_handlePersonaChanged);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.builder(context, _name);
}

class _KeyboardAwareInputBarSlot extends StatelessWidget {
  const _KeyboardAwareInputBarSlot({required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) {
    final double safeBottom = MediaQuery.paddingOf(context).bottom;
    final double keyboardInset = MediaQuery.viewInsetsOf(context).bottom;
    final double bottomSpacing = math.max(
      safeBottom + 20.0,
      keyboardInset + 12.0,
    );
    return Padding(
      padding: EdgeInsets.fromLTRB(16.0, 0.0, 16.0, bottomSpacing),
      child: child,
    );
  }
}
