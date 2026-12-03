import 'dart:async';
import 'dart:convert' show utf8;
import 'dart:io' show Platform;
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/services.dart';

import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/customize_screen.dart';
import 'package:luna/screens/persona_screen.dart';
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
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_liquid_sidebar.dart';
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
  const LunaApp({super.key, this.onEnter});

  final VoidCallback? onEnter;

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
            child: const LunaRootRouteParallaxHost(child: LunaHomePage()),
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

class LunaHomePage extends StatefulWidget {
  const LunaHomePage({super.key, this.chatCompletion});

  @visibleForTesting
  final LunaChatCompletion? chatCompletion;

  static const Key topSidebarButtonKey = Key('luna_top_sidebar_button');
  static const Key topCenterCapsuleKey = Key('luna_top_center_capsule');
  static const Key topNewChatButtonKey = Key('luna_top_new_chat_button');

  @override
  State<LunaHomePage> createState() => _LunaHomePageState();
}

class _LunaReplyTurn {
  const _LunaReplyTurn(
    this.conversationId,
    this.id, {
    required this.useLiveApi,
  });

  final String conversationId;
  final String id;
  final bool useLiveApi;
}

class _LunaReplyFailure implements Exception {
  const _LunaReplyFailure(this.event);

  final LunaEvent event;
}

class _LunaHomePageState extends State<LunaHomePage>
    with SingleTickerProviderStateMixin, WidgetsBindingObserver {
  static const double _topButtonSize = 46.0;
  static const double _topHorizontalInset = 16.0;
  static const double _topVerticalOffset = 10.0;
  static const int _encodedPhotoCacheBudget = 8 * 1024 * 1024;
  static const int _reactionLeadMs = 240;
  static const _interjectionContext =
      '本轮有用户消息是在你先前的回复投递中途发出的。历史按回复轮次排列，那轮的剩余消息现已全部发出。'
      '若插话里是请你把上一轮说完，按已完成处理。有新内容就接着回应。用户明确要求再说一遍、引用或更正时，照实际要求回应。';

  // Responsive, silky physical spring (slight ~2% organic liquid settle on open,
  // crisp critically-damped retraction on close — zero slow ease-in stiffness).
  static const SpringDescription _openSpring = SpringDescription(
    mass: 1.0,
    stiffness: 215.0,
    damping: 21.5,
  );
  static const SpringDescription _closeSpring = SpringDescription(
    mass: 1.0,
    stiffness: 320.0,
    damping: 33.0,
  );
  static const Tolerance _springTolerance = Tolerance(
    distance: 0.005,
    velocity: 0.02,
  );

  final GlobalKey<LiquidGlassInputBarState> _inputBarKey =
      GlobalKey<LiquidGlassInputBarState>();
  final _composerController = TextEditingController();
  final _composerDrafts = LunaComposerDrafts();
  String? _composerScope;
  String? _pendingComposerPick;
  bool _editedBeforeRestore = false;

  LunaComposerDraft? get _composerDraft =>
      _composerScope == null ? null : _composerDrafts[_composerScope!];
  List<LunaPickedPhoto> get _composerPhotos =>
      _composerDraft?.photos ?? const [];

  late final AnimationController _sidebarController;

  final List<LunaConversationSummary> _conversations =
      <LunaConversationSummary>[];
  final Map<String, List<LunaChatMessage>> _messagesByConversation =
      <String, List<LunaChatMessage>>{};
  List<LunaChatMessage>? _quoteIndexedMessages;
  Map<String, LunaChatMessage> _quoteSources = const {};
  Future<void>? _memoryReconciliation;
  final Map<String, int> _memoryRequests = {};
  final Set<String> _queuedMaintenance = {};
  final Set<String> _maintaining = {};
  final Map<String, Timer> _reflectionTimers = {};
  final Set<int> _reflectionRequests = {};
  int? _replyRequest;
  final Map<String, LunaEncodedPhoto> _encodedPhotoCache =
      <String, LunaEncodedPhoto>{};
  int _encodedPhotoCacheBytes = 0;
  late final Future<void> _historyReady;
  bool _historyHydrated = false;
  bool _historyLoadFailed = false;
  final ValueNotifier<double> _inputBarVisibleHeight = ValueNotifier<double>(
    56.0,
  );
  String? _activeConversationId;
  String? _conversationEntryMessageId;
  int _conversationSeq = 0;
  int _messageSeq = 0;
  int _replySeq = 0;
  int _replyGen = 0;
  final List<_LunaReplyTurn> _replyQueue = [];
  _LunaReplyTurn? _activeReplyTurn;
  _LunaReplyTurn? _mergingReplyTurn;
  bool _chatPaused = false;
  Timer? _mergeSendTimer;
  Timer? _segmentTimer;
  Completer<void>? _segmentDeliveryCompleter;
  LunaChatMessage? _recallPreview;
  ({String messageId, String emoji})? _reactionPreview;
  ({
    List<LunaChatMessage> source,
    LunaChatMessage? recall,
    ({String messageId, String emoji})? reaction,
    List<LunaChatMessage> visible,
  })?
  _feedProjection;
  final _interactionRandom = math.Random();

  bool _sidebarTargetOpen = false;
  bool _isPhotoMenuOpen = false;
  bool _shouldInterceptBack = false;
  bool _restoredFeed = false;
  final _topPillStatus = ValueNotifier(LunaTopPillStatus.idle);
  late final _typingRhythm = LunaTypingRhythm(_setAiTyping);
  int _sidebarAnimGen = 0;

  void _setAiTyping(bool typing) {
    if (mounted) {
      _topPillStatus.value = typing
          ? LunaTopPillStatus.typing
          : LunaTopPillStatus.idle;
    }
  }

  static final RegExp _gifIntentRegex = RegExp(
    r'(动图|动态图|表情包动图|\bgif\b|animated\s+gif)',
    caseSensitive: false,
  );

  bool _looksLikeGifRequest(String text) {
    return _gifIntentRegex.hasMatch(text.trim());
  }

  bool get _isSidebarOpen =>
      _sidebarTargetOpen || _sidebarController.value > 0.01;

  void _syncBackInterception() {
    final bool next = _isSidebarOpen || _isPhotoMenuOpen;
    if (_shouldInterceptBack == next || !mounted) return;
    setState(() => _shouldInterceptBack = next);
  }

  void _handlePhotoMenuOpenChanged(bool isOpen) {
    if (_isPhotoMenuOpen == isOpen) return;
    _isPhotoMenuOpen = isOpen;
    _syncBackInterception();
  }

  void _handleBackInvoked(bool didPop, Object? _) {
    if (didPop) {
      unawaited(_composerDrafts.flush());
      return;
    }
    if (_isSidebarOpen) {
      _closeSidebar();
    } else if (_isPhotoMenuOpen) {
      _inputBarKey.currentState?.closeMenu();
    }
  }

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    LunaRustBridge.personaLibrary.addListener(_handleComposerRoleChanged);
    _sidebarController = AnimationController.unbounded(vsync: this, value: 0.0)
      ..addListener(_syncBackInterception);
    _historyReady = _hydratePersistedChatHistory();
  }

  @override
  void didHaveMemoryPressure() {
    _encodedPhotoCache.clear();
    _encodedPhotoCacheBytes = 0;
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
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
      // Keep the active request alive while Android leaves the process running.
      if (state == AppLifecycleState.detached && _cancelPendingReply()) {
        setState(() {});
        _persistChatHistory();
      } else if (_historyHydrated) {
        _runDetached(LunaChatStorage.flushPending(), LunaEvent.storageFailed);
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
    final LunaChatHistorySnapshot? saved;
    try {
      await _composerDrafts.restore(history);
      saved = await history;
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      if (!mounted) return;
      setState(() {
        _historyLoadFailed = true;
        _historyHydrated = true;
      });
      showLunaToast(context, '聊天记录暂时无法读取，请重启后重试', isError: true);
      return;
    }
    if (!mounted) return;
    if (saved != null) {
      _memoryReconciliation = _reconcileMemory(saved.conversations);
      _runDetached(_backfillMemory(saved), LunaEvent.memoryFailed);
    }
    setState(() {
      if (saved != null && !saved.isEmpty) {
        _restoredFeed = true;
        // Restore sequence numbers before any action can allocate a new ID.
        _conversations.addAll(saved.conversations);
        _resortConversations();
        _messagesByConversation.addAll(saved.messagesByConversation);
        _conversationSeq = saved.conversationSeq;
        _messageSeq = saved.messageSeq;
        _activeConversationId = saved.activeConversationId;
      }
      _activateComposerScope(keepText: _editedBeforeRestore);
      _historyHydrated = true;
    });
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    LunaRustBridge.personaLibrary.removeListener(_handleComposerRoleChanged);
    unawaited(_composerDrafts.flush());
    _composerController.dispose();
    for (final id in _memoryRequests.values) {
      LunaRustBridge.cancelRequest(id);
    }
    _memoryRequests.clear();
    _queuedMaintenance.clear();
    for (final timer in _reflectionTimers.values) {
      timer.cancel();
    }
    for (final request in _reflectionRequests) {
      LunaRustBridge.cancelRequest(request);
    }
    _cancelPendingReply(retryable: false, resetPill: false);
    _topPillStatus.dispose();
    _inputBarVisibleHeight.dispose();
    _sidebarController
      ..removeListener(_syncBackInterception)
      ..dispose();
    super.dispose();
  }

  void _openSidebar({double velocity = 1.35}) {
    FocusManager.instance.primaryFocus?.unfocus();
    if (_sidebarTargetOpen &&
        !_sidebarController.isAnimating &&
        _sidebarController.value == 1.0) {
      _inputBarKey.currentState?.closeMenu();
      return;
    }
    _sidebarTargetOpen = true;
    _inputBarKey.currentState?.closeMenu();
    _syncBackInterception();
    final int gen = ++_sidebarAnimGen;
    final double start = _sidebarController.value.clamp(0.0, 1.1);
    final double clampedVelocity = velocity.clamp(-6.0, 6.0);
    _sidebarController
        .animateWith(
          SpringSimulation(
            _openSpring,
            start,
            1.0,
            clampedVelocity,
            tolerance: _springTolerance,
          ),
        )
        .whenComplete(() {
          if (mounted &&
              gen == _sidebarAnimGen &&
              _sidebarTargetOpen &&
              !_sidebarController.isAnimating &&
              (_sidebarController.value - 1.0).abs() < 0.02) {
            _sidebarController.value = 1.0;
          }
        });
  }

  void _closeSidebar({double velocity = -1.35}) {
    dismissLunaToast();
    if (!_sidebarTargetOpen &&
        !_sidebarController.isAnimating &&
        _sidebarController.value <= 0.0) {
      return;
    }
    _sidebarTargetOpen = false;
    _syncBackInterception();
    final int gen = ++_sidebarAnimGen;
    final double start = _sidebarController.value.clamp(0.0, 1.1);
    final double clampedVelocity = velocity.clamp(-8.0, 2.0);
    final SpringSimulation sim = SpringSimulation(
      _closeSpring,
      start,
      0.0,
      clampedVelocity,
      tolerance: _springTolerance,
    );
    _sidebarController.animateWith(sim).whenComplete(() {
      if (mounted &&
          gen == _sidebarAnimGen &&
          !_sidebarTargetOpen &&
          !_sidebarController.isAnimating &&
          _sidebarController.value < 0.01) {
        _sidebarController.value = 0.0;
      }
    });
  }

  void _handleSidebarDragUpdate(double normalizedDelta) {
    _sidebarAnimGen++;
    _sidebarController.value = (_sidebarController.value + normalizedDelta)
        .clamp(0.0, 1.04);
  }

  void _handleSidebarDragEnd(double velocityPxPerSec) {
    final double screenWidth = MediaQuery.sizeOf(context).width;
    final double drawerWidth = math
        .min(screenWidth * 0.785, 340.0)
        .clamp(1.0, 340.0);
    final double normalizedVelocity = velocityPxPerSec / drawerWidth;
    if (velocityPxPerSec < -260.0 || _sidebarController.value < 0.52) {
      _closeSidebar(velocity: math.min(normalizedVelocity, -0.8));
    } else {
      _openSidebar(velocity: math.max(normalizedVelocity, 0.5));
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
    _mergingReplyTurn = null;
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

  void _handleInputBarHeightChanged(double height) {
    if ((_inputBarVisibleHeight.value - height).abs() > 0.5) {
      _inputBarVisibleHeight.value = height;
    }
  }

  void _dismissCanvasFocusAndMenu() {
    FocusManager.instance.primaryFocus?.unfocus();
    _inputBarKey.currentState?.closeMenu();
  }

  String get _activeComposerScope => switch (_activeConversationId) {
    final id? => LunaComposerDrafts.chatScope(id),
    null => LunaComposerDrafts.roleScope(LunaRustBridge.activeCharacterCard.id),
  };

  void _activateComposerScope({bool keepText = false}) {
    final scope = _activeComposerScope;
    if (_composerScope == scope) return;
    unawaited(_composerDrafts.flush());
    _composerScope = scope;
    _inputBarKey.currentState?.closeMenu();
    final draft = _composerDraft;
    if (keepText) {
      // Typing during startup wins over text from the disk snapshot.
      _updateComposer(draft?.quoteId, _composerPhotos);
      unawaited(_composerDrafts.flush());
    } else {
      final text = draft?.text ?? '';
      _composerController.value = TextEditingValue(
        text: text,
        selection: TextSelection.collapsed(offset: text.length),
      );
    }
  }

  void _handleComposerRoleChanged() {
    if (_composerScope != null && _composerScope != _activeComposerScope) {
      setState(_activateComposerScope);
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

  void _handleComposerTextChanged(String _) {
    if (_composerScope == null) _editedBeforeRestore = true;
    _updateComposer(_composerDraft?.quoteId, _composerPhotos);
  }

  LunaChatMessage? _quoteSource(String? id) {
    if (id == null) {
      _quoteIndexedMessages = null;
      _quoteSources = const {};
      return null;
    }
    final messages = _messagesByConversation[_activeConversationId];
    if (!identical(messages, _quoteIndexedMessages)) {
      _quoteSources = {
        // Preserve the first eligible row if an imported history repeats an ID.
        for (final message in (messages ?? const <LunaChatMessage>[]).reversed)
          if (!message.isRecalled && !message.replyDeferred)
            message.id: message,
      };
      _quoteIndexedMessages = messages;
    }
    return _quoteSources[id];
  }

  void _quoteMessage(String id) {
    if (_quoteSource(id) == null) return;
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
    final scope = _composerScope;
    if (!_historyHydrated || _historyLoadFailed || scope == null) return;
    _pendingComposerPick = scope;
    try {
      final picked = await LunaPhotoPicker.pickPhoto();
      if (!mounted || picked == null || _pendingComposerPick != scope) return;
      final staged = await _composerDrafts.stagePhoto(picked);
      if (!mounted || _pendingComposerPick != scope) {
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
      if (_composerScope == scope) setState(() {});
      unawaited(_composerDrafts.flush());
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      if (mounted && _composerScope == scope && _pendingComposerPick == scope) {
        showLunaToast(context, '暂时无法添加这张图片', isError: true);
      }
    } finally {
      _pendingComposerPick = null;
    }
  }

  void _cancelComposerPick(String? scope) {
    if (_pendingComposerPick == scope) _pendingComposerPick = null;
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
    _cancelComposerPick(_composerScope);
    _composerController.clear();
    setState(() => _updateComposer(null, const []));
    unawaited(_composerDrafts.flush());
  }

  void _startNewChat() {
    if (_historyLoadFailed) return;
    if (!_historyHydrated) {
      _runDetached(
        _historyReady.then((_) {
          if (mounted) _startNewChat();
        }),
        LunaEvent.storageFailed,
      );
      return;
    }
    _cancelPendingReply();
    _dismissCanvasFocusAndMenu();
    setState(() {
      _activeConversationId = null;
      _conversationEntryMessageId = null;
      _activateComposerScope();
    });
    _persistChatHistory();
    if (_sidebarController.value > 0.0) {
      _closeSidebar();
    }
    if (kDebugMode) {
      debugPrint('[Luna] Started new chat session');
    }
  }

  void _handleSelectConversation(String id) {
    if (_historyLoadFailed) return;
    if (!_historyHydrated) {
      _runDetached(
        _historyReady.then((_) {
          if (mounted) _handleSelectConversation(id);
        }),
        LunaEvent.storageFailed,
      );
      return;
    }
    if (_activeConversationId == id) {
      _closeSidebar();
      return;
    }
    _cancelPendingReply();
    setState(() {
      _activeConversationId = id;
      _conversationEntryMessageId = null;
      _activateComposerScope();
    });
    _persistChatHistory();
    _scheduleMaintenance(id);
    _closeSidebar();
    if (kDebugMode) {
      debugPrint('[Luna] Switched conversation: $id');
    }
  }

  void _handlePersonaTap() {
    unawaited(_composerDrafts.flush());
    FocusManager.instance.primaryFocus?.unfocus();
    Navigator.of(context).push<void>(
      LunaGlassPageRoute<void>(builder: (_) => const PersonaScreen()),
    );
  }

  void _resortConversations() {
    final List<LunaConversationSummary> pinned = _conversations
        .where((LunaConversationSummary c) => c.isPinned && !c.isArchived)
        .toList(growable: false);
    final List<LunaConversationSummary> regular = _conversations
        .where((LunaConversationSummary c) => !c.isPinned && !c.isArchived)
        .toList(growable: false);
    final List<LunaConversationSummary> archived = _conversations
        .where((LunaConversationSummary c) => c.isArchived)
        .toList(growable: false);
    _conversations
      ..clear()
      ..addAll(pinned)
      ..addAll(regular)
      ..addAll(archived);
  }

  void _handleTogglePinConversation(String id) {
    final int idx = _conversations.indexWhere((c) => c.id == id);
    if (idx < 0) return;
    HapticFeedback.selectionClick();
    final bool nextPinned = !_conversations[idx].isPinned;
    setState(() {
      _conversations[idx] = _conversations[idx].copyWith(isPinned: nextPinned);
      _resortConversations();
    });
    _persistChatHistory();
  }

  void _handleRenameConversation(String id, String newTitle) {
    final int idx = _conversations.indexWhere((c) => c.id == id);
    final String clean = newTitle.trim();
    if (idx < 0 || clean.isEmpty) return;
    HapticFeedback.selectionClick();
    setState(() {
      _conversations[idx] = _conversations[idx].copyWith(title: clean);
    });
    _persistChatHistory();
  }

  void _handleToggleArchiveConversation(String id) {
    final int idx = _conversations.indexWhere((c) => c.id == id);
    if (idx < 0) return;
    final bool nextArchived = !_conversations[idx].isArchived;
    setState(() {
      _conversations[idx] = _conversations[idx].copyWith(
        isArchived: nextArchived,
        isPinned: nextArchived ? false : _conversations[idx].isPinned,
      );
      _resortConversations();
      if (nextArchived && _activeConversationId == id) {
        _cancelPendingReply();
        _activeConversationId = null;
        _activateComposerScope();
      }
    });
    _persistChatHistory();
    showLunaToast(
      context,
      nextArchived ? '已归档对话' : '已取消归档',
      anchor: LunaToastAnchor.sidebar,
    );
  }

  void _handleDeleteConversation(String id) {
    final int idx = _conversations.indexWhere((c) => c.id == id);
    if (idx < 0) return;
    _cancelComposerPick(LunaComposerDrafts.chatScope(id));
    final List<LunaChatMessage> deletedMessages =
        _messagesByConversation[id] ?? const <LunaChatMessage>[];
    LunaRustBridge.cancelRequest(_memoryRequests.remove(id));
    final cardId = _conversations[idx].characterCardId;
    _queuedMaintenance.remove(id);
    setState(() {
      _conversations.removeAt(idx);
      _messagesByConversation.remove(id);
      if (_activeConversationId == id) {
        _cancelPendingReply(retryable: false);
        _activeConversationId = null;
        _activateComposerScope();
      }
    });
    for (final LunaChatMessage message in deletedMessages) {
      for (final LunaPickedPhoto photo in message.photos) {
        _removeCachedPhoto(photo.path);
      }
    }
    _runDetached(
      _persistChatHistory(discardBackup: true).then((bool saved) async {
        if (saved) {
          await _composerDrafts.forgetConversation(id);
          if (cardId != null) {
            try {
              await _memoryReconciliation;
              await LunaRustBridge.deleteMemoryHistory(id, cardId);
            } catch (_) {
              LunaDiagnostics.record(LunaEvent.memoryFailed);
            }
          }
          await LunaChatStorage.deleteConversationMedia(
            id,
            deletedMessages: deletedMessages,
          );
        }
        if (!mounted) return;
        showLunaToast(
          context,
          saved ? '已删除对话' : '暂时无法保存对话删除',
          anchor: LunaToastAnchor.sidebar,
          isDestructive: true,
        );
      }),
      LunaEvent.storageFailed,
    );
  }

  void _handleCustomizeTap() {
    unawaited(_composerDrafts.flush());
    FocusManager.instance.primaryFocus?.unfocus();
    Navigator.of(context).push<void>(
      LunaGlassPageRoute<void>(builder: (_) => const CustomizeScreen()),
    );
  }

  void _handleSettingsTap() {
    unawaited(_composerDrafts.flush());
    FocusManager.instance.primaryFocus?.unfocus();
    Navigator.of(context).push<void>(
      LunaGlassPageRoute<void>(builder: (_) => const SettingsScreen()),
    );
  }

  LunaConversationSummary? _conversation(String? id) {
    if (id == null) return null;
    return _conversations
        .where((conversation) => conversation.id == id)
        .firstOrNull;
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

  Future<LunaPickedPhoto?> _prepareReplyImage({
    required String conversationId,
    required int gen,
    required ImageGenDirectiveDto directive,
    required List<LunaChatMessage> history,
  }) async {
    _typingRhythm.waitForMedia();

    // Silent img2img: prefer the latest user photo in recent turns, and fall back
    // to a recent AI photo so requests like "re-shoot/edit that last photo" work.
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
    final photos = await LunaChatStorage.persistConversationPhotos(
      conversationId: conversationId,
      photos: [savedPhoto],
    );
    return photos.single;
  }

  bool _isCurrentReply(String conversationId, int gen) =>
      mounted && gen == _replyGen && _activeConversationId == conversationId;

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
    setState(() => _reactionPreview = (messageId: owner.id, emoji: emoji));
  }

  void _stageReply(
    _LunaReplyTurn turn,
    List<String> segments, {
    RecallDirectiveDto? recall,
    String? replyToMessageId,
    String? reactionEmoji,
    LunaPickedPhoto? photo,
    List<String> postImageSegments = const [],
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

    final quote = _validAiReplySource(turn.conversationId, replyToMessageId);
    final staged = <LunaChatMessage>[
      for (final (index, segment) in segments.indexed) ...[
        if (recall != null && index == recall.precedingSegments)
          stage(recall: (text: recall.draft, atMs: 0)),
        stage(text: segment, replyTo: index == 0 ? quote : null),
      ],
      if (photo != null)
        stage(photo: photo, replyTo: segments.isEmpty ? quote : null),
      for (final segment in postImageSegments) stage(text: segment),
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
        // Persist with the queued bubble. The preview is committed on delivery.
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
    setState(() {
      _messagesByConversation[conversationId] = List.unmodifiable(messages);
      if (conversationId == _activeConversationId &&
          _composerDraft?.quoteId != null &&
          _quoteSource(_composerDraft?.quoteId) == null) {
        _updateComposer(null, _composerPhotos);
      }
    });
    _persistChatHistory();
  }

  Future<void> _deliverReplySegments({
    required _LunaReplyTurn turn,
    required int gen,
    required ImmersiveModeConfigDto immersive,
  }) async {
    final conversationId = turn.conversationId;
    final staged = _messagesByConversation[conversationId]!
        .where((message) => !message.isUser && message.replyTurnId == turn.id)
        .toList(growable: false);
    final start = staged.indexWhere((message) => message.replyDeferred);
    if (start < 0) return;
    // A restored reply has no in-memory reaction preview yet.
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
      if (turn.useLiveApi && immersive.enabled && text.isNotEmpty) {
        final characters = text.characters.length;
        await _typingRhythm.waitForBubble(
          typingMs: characters * immersive.charDelayMs,
          characters: characters,
          reuseWaiting: i == 0,
        );
        if (!_isCurrentReply(conversationId, gen)) return;
      } else if (i > 0 && staged[i - 1].hasPhotos && text.isNotEmpty) {
        if (!await _waitForReplySegment(conversationId, gen, 650)) return;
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
      // The correction remains durable and queued until its own typing time.
      _saveReplyMessages(conversationId, current);
      if (!await _waitForReplySegment(conversationId, gen, holdMs)) return;
      setState(() => _recallPreview = null);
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
      // Legacy snapshots lack user group IDs. An assistant bubble or a
      // reaction on an older, adjacent user message marks a new turn there.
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

  void _removeCachedPhoto(String path) {
    final LunaEncodedPhoto? removed = _encodedPhotoCache.remove(path);
    _encodedPhotoCacheBytes -= removed?.base64Data.length ?? 0;
  }

  Future<LunaEncodedPhoto?> _loadEncodedPhoto(LunaPickedPhoto photo) async {
    final LunaEncodedPhoto? cached = _encodedPhotoCache.remove(photo.path);
    if (cached != null) {
      _encodedPhotoCache[photo.path] = cached;
      return cached;
    }
    final int gen = _replyGen;
    final LunaEncodedPhoto? encoded =
        await LunaPhotoPicker.encodePhotoForVision(photo);
    if (encoded == null || !mounted || gen != _replyGen) return encoded;

    // Base64 is ASCII and stored as a one-byte Dart string on Android.
    final int bytes = encoded.base64Data.length;
    if (bytes <= _encodedPhotoCacheBudget) {
      _removeCachedPhoto(photo.path);
      while (_encodedPhotoCacheBytes + bytes > _encodedPhotoCacheBudget) {
        _removeCachedPhoto(_encodedPhotoCache.keys.first);
      }
      _encodedPhotoCache[photo.path] = encoded;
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

    // Pending sends can already be queued behind this attempt. Include them
    // in order, while preserving any retry with a previously delivered prefix.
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
    int mergeDelayMs = 0,
    bool replacesActive = false,
  }) {
    if (!identical(_mergingReplyTurn, turn)) {
      _replyQueue.insert(replacesActive ? 0 : _replyQueue.length, turn);
    }
    if (mergeDelayMs > 0) {
      _mergeSendTimer?.cancel();
      _mergingReplyTurn = turn;
      _mergeSendTimer = Timer(Duration(milliseconds: mergeDelayMs), () {
        _clearMergeWindow();
        _drainReplyQueue();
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

  void _retryReply(String conversationId, String messageId) {
    if (_activeConversationId != conversationId || _chatPaused) return;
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
      final immersive = LunaRustBridge.immersiveFor(cardId ?? '');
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
            immersive: immersive,
            requestId: _replyRequest,
            timeContext: timeContext,
            // Retry at the original user turn and use only completed history.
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
          _stageReply(
            turn,
            immersive.enabled
                ? LunaRustBridge.splitImmersiveReply(
                    reply,
                    removePunctuation: immersive.removePunctuation,
                  )
                : [reply],
          );
          // A merge window already provided the delay for a merged demo reply.
          if (!(immersive.enabled && immersive.mergeSendEnabled) &&
              !await _waitForReplySegment(conversationId, gen, 520)) {
            return;
          }
        }
      }
      if (!_isCurrentReply(conversationId, gen)) return;
      await _deliverReplySegments(turn: turn, gen: gen, immersive: immersive);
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
    if (failure != null) {
      LunaDiagnostics.record(failure);
    } else {
      if (turn.useLiveApi) LunaDiagnostics.record(LunaEvent.chatReady);
      _scheduleMaintenance(conversationId);
    }
    _drainReplyQueue();
  }

  Future<void> _dispatchLiveCompletion({
    required _LunaReplyTurn turn,
    required int gen,
    required CharacterCardDto card,
    required ImmersiveModeConfigDto immersive,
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

    // Budget up to the 4 most recent user images in the active window so
    // vision payloads stay crisp & fast while older turns don't bloat requests.
    const int maxVisionImagesInWindow = 4;
    final Map<String, List<ChatImageInput>> encodedByMessageId =
        <String, List<ChatImageInput>>{};
    int remainingImageBudget = maxVisionImagesInWindow;
    int remainingImageBytes = 16 * 1024 * 1024;
    for (int i = window.length - 1; i >= 0 && remainingImageBudget > 0; i--) {
      final LunaChatMessage msg = window[i];
      if (!msg.isUser || msg.isRecalled || msg.photos.isEmpty) continue;
      final List<ChatImageInput> msgImages = <ChatImageInput>[];
      for (final LunaPickedPhoto photo in msg.photos) {
        if (remainingImageBudget <= 0) break;
        final LunaEncodedPhoto? encoded = await _loadEncodedPhoto(photo);
        if (!mounted || gen != _replyGen) return;
        if (encoded != null &&
            encoded.base64Data.length <= remainingImageBytes) {
          msgImages.add(
            ChatImageInput(
              mimeType: encoded.mimeType,
              base64Data: encoded.base64Data,
            ),
          );
          remainingImageBytes -= encoded.base64Data.length;
          remainingImageBudget--;
        }
      }
      if (msgImages.isNotEmpty) {
        encodedByMessageId[msg.id] = msgImages;
      }
    }

    if (!mounted ||
        gen != _replyGen ||
        _activeConversationId != conversationId) {
      return;
    }

    // Coalesce consecutive user turns cleanly when merge-send is active so the
    // upstream API always receives strict alternating conversational context
    // without ever dropping attached images.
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
      final List<ChatImageInput> images =
          encodedByMessageId[msg.id] ?? const <ChatImageInput>[];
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
      // An assistant photo in a multi-bubble turn has no body in the
      // provider request, but its send time still belongs to the timeline.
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
      final quote = msg.isUser && msg.replyToMessageId != null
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
    // The preceding reply stays intact in provider history. A queued send
    // may have arrived before some of that already completed reply was seen.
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
    final complete =
        widget.chatCompletion ?? LunaRustBridge.sendLiveChatMessage;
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

    if (!mounted ||
        gen != _replyGen ||
        _activeConversationId != conversationId) {
      return;
    }

    if (live == null) {
      throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
    }
    if (!live.ok) {
      throw _LunaReplyFailure(
        LunaDiagnostics.chatFailureFor(live.statusCode, live.errorMessage),
      );
    }
    _typingRhythm.apply(live.typingRhythm);

    ImageGenDirectiveDto? imageDirective = live.imageGenRequest;
    final bool userAskedForGif = _looksLikeGifRequest(latestUserTurnText);
    if (LunaRustBridge.isImageProviderReady) {
      if (imageDirective != null && userAskedForGif && !imageDirective.isGif) {
        imageDirective = ImageGenDirectiveDto(
          prompt: imageDirective.prompt,
          isGif: true,
          useImg2Img: imageDirective.useImg2Img,
        );
      } else if (imageDirective == null && userAskedForGif) {
        // Fallback safety net if a fast LLM answered in-character without
        // appending the hidden `[[GEN_GIF:...]]` tag.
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
        imageDirective != null && LunaRustBridge.isImageProviderReady;
    final List<String> postImageSegments = live.postImageSegments
        .map(LunaDirectiveSanitizer.sanitizeAssistantVisibleText)
        .where((String s) => s.isNotEmpty)
        .toList(growable: false);
    final List<String> rawSegments = live.segments.isNotEmpty
        ? live.segments
        : (postImageSegments.isEmpty && live.replyText.trim().isNotEmpty
              ? <String>[live.replyText]
              : const <String>[]);
    final cleanedSegments = rawSegments
        .map(LunaDirectiveSanitizer.sanitizeAssistantVisibleText)
        .toList(growable: false);
    final List<String> segments = <String>[
      ...cleanedSegments.where((s) => s.isNotEmpty),
      if (!hasImageTask) ...postImageSegments,
    ];
    RecallDirectiveDto? recall;
    if (live.recallDirective case final plan?
        when immersive.enabled && !hasImageTask) {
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
        history: allMessages,
      );
      if (!_isCurrentReply(conversationId, gen)) return;
      LunaDiagnostics.record(LunaEvent.imageReady);
    }
    _stageReply(
      turn,
      segments,
      recall: recall,
      replyToMessageId:
          live.replyToMessageId == interactionContext.singleUserMessageId
          ? null
          : live.replyToMessageId,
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

  bool _handleSend(LunaOutgoingMessage message) {
    final scope = _composerScope;
    if (!_historyHydrated || _historyLoadFailed || scope == null) return false;
    final String trimmedText = message.text.trim();
    final photos = _composerPhotos;
    if (trimmedText.isEmpty && photos.isEmpty) return false;

    final conversation = _conversation(_activeConversationId);
    final boundCardId = conversation?.characterCardId;
    final card = boundCardId == null
        ? LunaRustBridge.activeCharacterCard
        : LunaRustBridge.characterCard(boundCardId);
    if (card == null) {
      showLunaToast(context, '该会话的角色卡已删除，请新建对话', isError: true);
      return false;
    }
    final immersive = LunaRustBridge.immersiveFor(card.id);
    final useLiveApi =
        widget.chatCompletion != null ||
        LunaRustBridge.providerConfig.value.primaryModel.trim().isNotEmpty;
    final mergeDelayMs = immersive.enabled && immersive.mergeSendEnabled
        ? immersive.mergeSendDelayMs.clamp(500, 10000)
        : 0;

    final String singleLine = trimmedText.replaceAll('\n', ' ').trim();
    final String titleSource = singleLine.isNotEmpty ? singleLine : '图片对话';
    final List<int> titleRunes = titleSource.runes.toList(growable: false);
    final String summaryTitle = titleRunes.length > 26
        ? '${String.fromCharCodes(titleRunes.take(26))}…'
        : titleSource;

    final String userMessageId = 'msg_${++_messageSeq}';
    final quoteId = _quoteSource(_composerDraft?.quoteId)?.id;
    final targetConversationId =
        _activeConversationId ?? 'chat_${_conversationSeq + 1}';
    final current =
        _messagesByConversation[targetConversationId] ??
        const <LunaChatMessage>[];
    final replaced = _supersedeUnshownReply(targetConversationId, current);
    final delivering = _activeReplyTurn;
    final merging = _mergingReplyTurn;
    final turn =
        replaced.isEmpty &&
            mergeDelayMs > 0 &&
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
      replyToMessageId: quoteId,
      interjectedDuringReplyId:
          delivering?.conversationId == targetConversationId
          ? delivering!.id
          : null,
      replyTurnId: turn.id,
      replyState: LunaReplyState.pending,
    );
    final sentRevision = _composerDrafts.markSent(scope);
    _cancelComposerPick(scope);
    setState(() {
      _composerController.clear();
      if (_activeConversationId == null) {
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
      }
      if (conversation != null && boundCardId == null) {
        final index = _conversations.indexOf(conversation);
        _conversations[index] = conversation.copyWith(characterCardId: card.id);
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
      _activateComposerScope();
    });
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

    _enqueueReply(
      turn,
      mergeDelayMs: mergeDelayMs,
      replacesActive: replaced.isNotEmpty,
    );
    return true;
  }

  List<LunaChatMessage> _visibleFeedMessages(List<LunaChatMessage> messages) {
    final recall = _recallPreview;
    final reaction = _reactionPreview;
    final cached = _feedProjection;
    if (cached != null &&
        identical(cached.source, messages) &&
        identical(cached.recall, recall) &&
        cached.reaction == reaction) {
      return cached.visible;
    }

    // History lists are replaced on mutation. Keep that same list when there
    // is nothing to project, and copy only when a message actually differs.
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

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safePadding = MediaQuery.paddingOf(context);
    final double topButtonTop = safePadding.top + _topVerticalOffset;
    final Rect sidebarOriginRect = Rect.fromLTWH(
      _topHorizontalInset,
      topButtonTop,
      _topButtonSize,
      _topButtonSize,
    );
    final activeConversationId = _activeConversationId;
    final conversationCardId = _conversation(activeConversationId)
        ?.characterCardId;
    final preview = _recallPreview;
    final feedMessages = _visibleFeedMessages(
      _messagesByConversation[activeConversationId] ??
          const <LunaChatMessage>[],
    );
    final replySource = _quoteSource(_composerDraft?.quoteId);

    // Main chat stage notifies nested LiquidGlassBackdrop nodes during sidebar
    // parallax transforms so every glass SDF stays in exact pixel lockstep.
    final Widget mainChatStage = LiquidGlassTransformScope(
      repaint: _sidebarController,
      child: Stack(
        children: <Widget>[
          // 1. Conversation feed scrolling behind floating Liquid Glass bars.
          //    Isolated in its own RepaintBoundary so dragging the sidebar
          //    never forces per-frame re-rasterization of the 2-pass blur.
          Positioned.fill(
            child: RepaintBoundary(
              child: GestureDetector(
                behavior: HitTestBehavior.translucent,
                onTap: _dismissCanvasFocusAndMenu,
                child: _ConversationDisplayName(
                  cardId: conversationCardId,
                  builder: (context, name) => LunaChatFeed(
                    conversationId: _activeConversationId,
                    conversationEntryMessageId: _conversationEntryMessageId,
                    characterDisplayName: name,
                    messages: feedMessages,
                    pendingRecallMessageId: preview?.id,
                    onReply: _quoteMessage,
                    onRetry: activeConversationId == null
                        ? null
                        : (id) => _retryReply(activeConversationId, id),
                    replyPreviewVisible: replySource != null,
                    inputBarHeightListenable: _inputBarVisibleHeight,
                    suppressNextEntranceAnimation: _restoredFeed,
                  ),
                ),
              ),
            ),
          ),

          // 2. Floating Liquid Glass typing bar anchored above bottom/keyboard inset.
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
                    onSubmit: _historyHydrated && !_historyLoadFailed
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
                    onMenuOpenChanged: _handlePhotoMenuOpenChanged,
                    onVisibleHeightChanged: _handleInputBarHeightChanged,
                  ),
                ),
              ),
            ),
          ),

          // Top-left circular Liquid Glass sidebar trigger.
          Positioned(
            left: _topHorizontalInset,
            top: topButtonTop,
            child: LiquidGlassCircleButton(
              key: LunaHomePage.topSidebarButtonKey,
              size: _topButtonSize,
              rimIntensity: 0.72,
              bodyAlpha: 0.36,
              motion: LiquidButtonMotion.dropletSquish,
              semanticsLabel: '打开侧边栏',
              onTap: _openSidebar,
              child: const LunaGlyph.menuBars(size: 20.0),
            ),
          ),

          // Top-center Dynamic Liquid Glass status capsule:
          // shows character display name (`remarkName` or `name`) at rest and
          // fluidly stretches into `对方正在输入` while the AI is typing.
          Positioned(
            left: 0.0,
            right: 0.0,
            top: topButtonTop + 1.0,
            child: Center(
              child: _ConversationDisplayName(
                cardId: conversationCardId,
                builder: (context, name) {
                  return ValueListenableBuilder<AppearanceConfigDto>(
                    valueListenable: LunaRustBridge.appearanceConfig,
                    builder:
                        (
                          BuildContext context,
                          AppearanceConfigDto appearance,
                          _,
                        ) {
                          final double screenW = MediaQuery.sizeOf(context)
                              .width;
                          final double maxPillW = (screenW - 144.0).clamp(
                            164.0,
                            264.0,
                          );
                          return ValueListenableBuilder<LunaTopPillStatus>(
                            valueListenable: _topPillStatus,
                            builder: (context, status, _) =>
                                LunaTopStatusLiquidPill(
                                  key: LunaHomePage.topCenterCapsuleKey,
                                  displayName: name,
                                  isTyping: status != LunaTopPillStatus.idle,
                                  status: status,
                                  accentColor: Color(appearance.accentColor),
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

          // Top-right circular Liquid Glass new-chat button.
          Positioned(
            right: _topHorizontalInset,
            top: topButtonTop,
            child: LiquidGlassCircleButton(
              key: LunaHomePage.topNewChatButtonKey,
              size: _topButtonSize,
              rimIntensity: 0.72,
              bodyAlpha: 0.36,
              motion: LiquidButtonMotion.composeJelly,
              semanticsLabel: '新聊天',
              onTap: _startNewChat,
              child: const LunaGlyph.newChat(size: 20.0),
            ),
          ),
        ],
      ),
    );

    return PopScope<Object?>(
      canPop: !_shouldInterceptBack,
      onPopInvokedWithResult: _handleBackInvoked,
      child: Scaffold(
        backgroundColor: LunaColors.pureBlack,
        resizeToAvoidBottomInset: false,
        body: LunaPageBackdrop(
          isChat: true,
          child: Stack(
            children: <Widget>[
              // 1. Main chat stage gently yielding rightward with depth as sidebar flows in.
              Positioned.fill(
                child: AnimatedBuilder(
                  animation: _sidebarController,
                  child: mainChatStage,
                  builder: (BuildContext context, Widget? child) {
                    final double t = _sidebarController.value.clamp(0.0, 1.05);
                    final Matrix4 transform;
                    if (t <= 0.0005) {
                      transform = Matrix4.identity();
                    } else {
                      final double shiftX = 14.0 * t;
                      final double scale = 1.0 - 0.026 * t.clamp(0.0, 1.0);
                      transform = Matrix4.diagonal3Values(scale, scale, 1.0)
                        ..setTranslationRaw(shiftX, 0.0, 0.0);
                    }
                    // Keep `Transform` mounted unconditionally so opening/closing
                    // the sidebar never unmounts `mainChatStage` or replays
                    // message/reaction animations.
                    return Transform(
                      alignment: Alignment.center,
                      transform: transform,
                      child: child,
                    );
                  },
                ),
              ),

              // 2. Spring-driven curved liquid-wave sidebar panel overlay.
              Positioned.fill(
                child: LunaLiquidSidebarOverlay(
                  controller: _sidebarController,
                  originRect: sidebarOriginRect,
                  conversations: _conversations,
                  activeConversationId: _activeConversationId,
                  onClose: _closeSidebar,
                  onCustomizeTap: _handleCustomizeTap,
                  onPersonaTap: _handlePersonaTap,
                  onSettingsTap: _handleSettingsTap,
                  onConversationSelected: _handleSelectConversation,
                  onTogglePinConversation: _handleTogglePinConversation,
                  onRenameConversation: _handleRenameConversation,
                  onToggleArchiveConversation: _handleToggleArchiveConversation,
                  onDeleteConversation: _handleDeleteConversation,
                  onNewChatTap: _startNewChat,
                  onDragUpdate: _handleSidebarDragUpdate,
                  onDragEnd: _handleSidebarDragEnd,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Isolates `MediaQuery.viewInsetsOf` rebuilds to only the bottom padding slot
/// so soft-keyboard animations never rebuild `mainChatStage` or the sidebar.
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
