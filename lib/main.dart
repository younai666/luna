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
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_directive_sanitizer.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_typing_rhythm.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/image_generation.dart';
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

void _runDetached(
  Future<dynamic> task,
  LunaEvent failure, {
  VoidCallback? onFailure,
}) {
  unawaited(
    task.then<void>(
      (_) {},
      onError: (Object error, StackTrace trace) {
        LunaDiagnostics.record(failure);
        onFailure?.call();
      },
    ),
  );
}

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  configureLunaSystemUi();
  // Pre-warm both Impeller optical shaders in parallel with widget tree build.
  _runDetached(LiquidGlassShaderCache.preloadAll(), LunaEvent.backgroundFailed);
  runApp(const LunaApp());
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
      final context = _appNavigator.currentState?.overlay?.context;
      if (context != null) {
        _runDetached(
          checkAndShowLunaUpdate(context, manual: false),
          LunaEvent.updateCheckFailed,
        );
      }
    });
  });
}

class LunaApp extends StatelessWidget {
  const LunaApp({super.key});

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
          home: const LunaRootRouteParallaxHost(child: LunaHomePage()),
        );
      },
    );
  }
}

class LunaHomePage extends StatefulWidget {
  const LunaHomePage({super.key});

  static const Key topSidebarButtonKey = Key('luna_top_sidebar_button');
  static const Key topCenterCapsuleKey = Key('luna_top_center_capsule');
  static const Key topNewChatButtonKey = Key('luna_top_new_chat_button');

  @override
  State<LunaHomePage> createState() => _LunaHomePageState();
}

class _LunaHomePageState extends State<LunaHomePage>
    with SingleTickerProviderStateMixin, WidgetsBindingObserver {
  static const double _topButtonSize = 46.0;
  static const double _topHorizontalInset = 16.0;
  static const double _topVerticalOffset = 10.0;
  static const int _encodedPhotoCacheBudget = 8 * 1024 * 1024;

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

  late final AnimationController _sidebarController;

  final List<LunaConversationSummary> _conversations =
      <LunaConversationSummary>[];
  final Map<String, List<LunaChatMessage>> _messagesByConversation =
      <String, List<LunaChatMessage>>{};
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
  String? _replyToMessageId;
  String? _conversationEntryMessageId;
  int _conversationSeq = 0;
  int _messageSeq = 0;
  int _replySeq = 0;
  int _replyGen = 0;
  Timer? _replyTimer;
  Timer? _mergeSendTimer;
  final List<Timer> _segmentTimers = <Timer>[];
  Completer<void>? _segmentDeliveryCompleter;
  ({LunaChatMessage? draft, String correctionId})? _recallPreview;

  bool _sidebarTargetOpen = false;
  bool _isPhotoMenuOpen = false;
  bool _shouldInterceptBack = false;
  bool _suppressFeedEntranceOnce = false;
  final _topPillStatus = ValueNotifier(LunaTopPillStatus.idle);
  late final _typingRhythm = LunaTypingRhythm(_setAiTyping);
  int _sidebarAnimGen = 0;

  void _setTopPillStatus(LunaTopPillStatus next) {
    if (mounted) _topPillStatus.value = next;
  }

  void _setAiTyping(bool typing) => _setTopPillStatus(
    typing ? LunaTopPillStatus.typing : LunaTopPillStatus.idle,
  );

  Future<void> _planTypingRhythm({
    required String conversationId,
    required int gen,
    required String cardId,
    required int? requestId,
    required List<ChatTurnInput> turns,
  }) async {
    final dialogue = turns
        .skip(math.max(0, turns.length - 4))
        .map((turn) {
          final speaker = turn.role == 'user' ? '用户' : '角色';
          final text = String.fromCharCodes(turn.content.runes.take(400));
          final media = turn.images.isEmpty ? '' : '（附有图片）';
          return '$speaker：$text$media';
        })
        .join('\n');
    final rhythm = await LunaRustBridge.planTypingRhythm(
      recentDialogue: dialogue,
      cardId: cardId,
      requestId: requestId,
    );
    if (_isCurrentReply(conversationId, gen)) _typingRhythm.apply(rhythm);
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
    if (didPop) return;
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
    _sidebarController = AnimationController.unbounded(vsync: this, value: 0.0)
      ..addListener(_syncBackInterception);
    _historyReady = _hydratePersistedChatHistory()
        .then<void>(
          (_) {},
          onError: (Object error, StackTrace trace) {
            LunaDiagnostics.record(LunaEvent.storageFailed);
            if (!mounted) return;
            setState(() => _historyLoadFailed = true);
            showLunaToast(context, '聊天记录暂时无法读取，请重启后重试', isError: true);
          },
        )
        .whenComplete(() => _historyHydrated = true);
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (_historyHydrated && state == AppLifecycleState.paused) {
      // Mutations already enqueue a save. Retry an interrupted write without
      // capturing a second snapshot on each lifecycle transition.
      _runDetached(LunaChatStorage.flushPending(), LunaEvent.storageFailed);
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
    final (saved, _) = await (
      LunaChatStorage.load(),
      !kIsWeb && Platform.isAndroid
          ? LunaRustBridge.ensureAppearanceReady()
          : Future<void>.value(),
    ).wait;
    if (!mounted || saved == null) return;
    _memoryReconciliation = _reconcileMemory(saved.conversations);
    _runDetached(_backfillMemory(saved), LunaEvent.memoryFailed);
    if (saved.isEmpty) return;
    setState(() {
      _suppressFeedEntranceOnce = true;
      // Sends and new-chat actions wait for this single initial snapshot, so
      // restored sequence numbers are known before allocating any new ID.
      _conversations.addAll(saved.conversations);
      _resortConversations();
      _messagesByConversation.addAll(saved.messagesByConversation);
      _conversationSeq = saved.conversationSeq;
      _messageSeq = saved.messageSeq;
      _activeConversationId = saved.activeConversationId;
    });
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _suppressFeedEntranceOnce) {
        setState(() => _suppressFeedEntranceOnce = false);
      }
    });
  }

  Future<void> _promoteMessagePhotosPermanently({
    required String conversationId,
    required String messageId,
    required List<LunaPickedPhoto> photos,
  }) async {
    if (photos.isEmpty) return;
    final List<LunaPickedPhoto> persisted =
        await LunaChatStorage.persistConversationPhotos(
          conversationId: conversationId,
          photos: photos,
        );
    if (!mounted) return;
    final List<LunaChatMessage>? current =
        _messagesByConversation[conversationId];
    if (current == null) return;
    final int idx = current.indexWhere(
      (LunaChatMessage m) => m.id == messageId,
    );
    if (idx < 0) return;

    bool changed = persisted.length != current[idx].photos.length;
    if (!changed) {
      for (int i = 0; i < persisted.length; i++) {
        if (persisted[i].path != current[idx].photos[i].path) {
          changed = true;
          break;
        }
      }
    }
    if (!changed) return;

    final List<LunaChatMessage> updated = List<LunaChatMessage>.from(current);
    updated[idx] = updated[idx].copyWith(photos: persisted);
    setState(() {
      _messagesByConversation[conversationId] =
          List<LunaChatMessage>.unmodifiable(updated);
    });
    _persistChatHistory();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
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
    _cancelPendingReply(resetPill: false);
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

  void _cancelPendingReply({bool resetPill = true}) {
    _replyGen++;
    _typingRhythm.stop();
    LunaRustBridge.cancelRequest(_replyRequest);
    _replyRequest = null;
    _replyTimer?.cancel();
    _replyTimer = null;
    _mergeSendTimer?.cancel();
    _mergeSendTimer = null;
    for (final Timer t in _segmentTimers) {
      t.cancel();
    }
    _segmentTimers.clear();
    if (_segmentDeliveryCompleter != null &&
        !_segmentDeliveryCompleter!.isCompleted) {
      _segmentDeliveryCompleter!.complete();
    }
    _segmentDeliveryCompleter = null;
    _recallPreview = null;
    if (resetPill) _setAiTyping(false);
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
    final messages = _messagesByConversation[_activeConversationId];
    if (messages == null ||
        !messages.any((message) => message.id == id && !message.isRecalled)) {
      return;
    }
    _inputBarKey.currentState?.closeMenu();
    if (_replyToMessageId != id) setState(() => _replyToMessageId = id);
    _inputBarKey.currentState?.focusComposer();
  }

  void _cancelQuote() {
    if (_replyToMessageId != null) setState(() => _replyToMessageId = null);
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
    FocusManager.instance.primaryFocus?.unfocus();
    _inputBarKey.currentState?.resetForNewChat();
    setState(() {
      _activeConversationId = null;
      _replyToMessageId = null;
      _conversationEntryMessageId = null;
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
    if (_activeConversationId == id) {
      _closeSidebar();
      return;
    }
    _cancelPendingReply();
    setState(() {
      _activeConversationId = id;
      _replyToMessageId = null;
      _conversationEntryMessageId = null;
    });
    _persistChatHistory();
    _scheduleMaintenance(id);
    _closeSidebar();
    if (kDebugMode) {
      debugPrint('[Luna] Switched conversation: $id');
    }
  }

  void _handlePersonaTap() {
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
        _replyToMessageId = null;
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
    final List<LunaChatMessage> deletedMessages =
        _messagesByConversation[id] ?? const <LunaChatMessage>[];
    LunaRustBridge.cancelRequest(_memoryRequests.remove(id));
    final cardId = _conversations[idx].characterCardId;
    _queuedMaintenance.remove(id);
    setState(() {
      _conversations.removeAt(idx);
      _messagesByConversation.remove(id);
      if (_activeConversationId == id) {
        _cancelPendingReply();
        _activeConversationId = null;
        _replyToMessageId = null;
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
    FocusManager.instance.primaryFocus?.unfocus();
    Navigator.of(context).push<void>(
      LunaGlassPageRoute<void>(builder: (_) => const CustomizeScreen()),
    );
  }

  void _handleSettingsTap() {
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

  void _appendAiBubble(
    String conversationId,
    String text, {
    String? replyToMessageId,
  }) {
    if (!mounted || _activeConversationId != conversationId) return;
    final String clean = LunaDirectiveSanitizer.sanitizeAssistantVisibleText(
      text,
    );
    if (clean.isEmpty) return;
    final LunaChatMessage aiMessage = LunaChatMessage(
      id: 'msg_${++_messageSeq}',
      sender: LunaMessageSender.ai,
      text: clean,
      sentAtMs: DateTime.now().millisecondsSinceEpoch,
      replyToMessageId: replyToMessageId,
    );
    _appendAiMessages(conversationId, [aiMessage]);
  }

  void _appendAiMessages(
    String conversationId,
    List<LunaChatMessage> messages,
  ) {
    setState(() {
      final current =
          _messagesByConversation[conversationId] ?? const <LunaChatMessage>[];
      _messagesByConversation[conversationId] =
          List<LunaChatMessage>.unmodifiable([...current, ...messages]);
    });
    _persistChatHistory();
  }

  void _appendAiPhotoBubble(
    String conversationId,
    LunaPickedPhoto photo, {
    String? replyToMessageId,
  }) {
    if (!mounted || _activeConversationId != conversationId) return;
    final String messageId = 'msg_${++_messageSeq}';
    final LunaChatMessage aiPhotoMessage = LunaChatMessage(
      id: messageId,
      sender: LunaMessageSender.ai,
      photos: <LunaPickedPhoto>[photo],
      sentAtMs: DateTime.now().millisecondsSinceEpoch,
      replyToMessageId: replyToMessageId,
    );
    _appendAiMessages(conversationId, [aiPhotoMessage]);
    _runDetached(
      _promoteMessagePhotosPermanently(
        conversationId: conversationId,
        messageId: messageId,
        photos: <LunaPickedPhoto>[photo],
      ),
      LunaEvent.storageFailed,
    );
  }

  void _applyReactionToLatestUserBubble(String conversationId, String emoji) {
    final String cleanEmoji = emoji.trim();
    if (!mounted || cleanEmoji.isEmpty) return;
    final List<LunaChatMessage> current =
        _messagesByConversation[conversationId] ?? const <LunaChatMessage>[];
    final int targetIdx = current.lastIndexWhere(
      (LunaChatMessage m) => m.isUser,
    );
    if (targetIdx < 0) return;
    final List<LunaChatMessage> updated = List<LunaChatMessage>.from(current);
    updated[targetIdx] = updated[targetIdx].copyWith(reactionEmoji: cleanEmoji);
    setState(() {
      _messagesByConversation[conversationId] =
          List<LunaChatMessage>.unmodifiable(updated);
    });
    _persistChatHistory();
  }

  Future<void> _fulfillImageDirective({
    required String conversationId,
    required int gen,
    required ImageGenDirectiveDto directive,
    required ImmersiveModeConfigDto immersive,
    Future<void>? waitForTextDelivery,
    List<String> postImageSegments = const <String>[],
    String? replyToMessageId,
  }) async {
    _setTopPillStatus(LunaTopPillStatus.searchingAlbum);

    // Silent img2img: prefer the latest user photo in recent turns, and fall back
    // to a recent AI photo so requests like "re-shoot/edit that last photo" work.
    ChatImageInput? referenceImage;
    if (directive.useImg2Img) {
      final List<LunaChatMessage> history =
          _messagesByConversation[conversationId] ?? const <LunaChatMessage>[];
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

    final GeneratedImageResultDto? result = await LunaRustBridge.generateImage(
      prompt: directive.prompt,
      isGif: directive.isGif,
      referenceImage: referenceImage,
    );

    if (!mounted ||
        gen != _replyGen ||
        _activeConversationId != conversationId) {
      return;
    }

    if (result == null || !result.ok) {
      if (waitForTextDelivery != null) {
        await waitForTextDelivery;
      }
      if (!mounted ||
          gen != _replyGen ||
          _activeConversationId != conversationId) {
        return;
      }
      _setTopPillStatus(LunaTopPillStatus.idle);
      if (result != null && result.errorMessage.isNotEmpty) {
        showLunaToast(context, result.errorMessage, isError: true);
      }
      return;
    }

    final LunaPickedPhoto? savedPhoto =
        await LunaPhotoPicker.saveGeneratedMedia(
          base64Data: result.base64Data,
          mimeType: result.mimeType,
          isSpriteSheetForGif: result.isSpriteSheetForGif,
        );

    if (waitForTextDelivery != null) {
      await waitForTextDelivery;
    }

    if (!mounted ||
        gen != _replyGen ||
        _activeConversationId != conversationId) {
      return;
    }

    if (savedPhoto != null) {
      _appendAiPhotoBubble(
        conversationId,
        savedPhoto,
        replyToMessageId: _validAiReplySource(conversationId, replyToMessageId),
      );
      if (postImageSegments.isNotEmpty) {
        _setTopPillStatus(LunaTopPillStatus.typing);
        final int leadDelayMs =
            (postImageSegments.first.runes.length * immersive.charDelayMs)
                .clamp(650, 1800);
        final Timer followUpTimer = Timer(
          Duration(milliseconds: leadDelayMs),
          () {
            if (!mounted ||
                gen != _replyGen ||
                _activeConversationId != conversationId) {
              return;
            }
            _runDetached(
              _deliverReplySegments(
                conversationId: conversationId,
                gen: gen,
                segments: postImageSegments,
                immersive: immersive,
              ),
              LunaEvent.chatFailed,
            );
          },
        );
        _segmentTimers.add(followUpTimer);
        return;
      }
    } else {
      showLunaToast(context, '图片保存失败', isError: true);
    }
    _setTopPillStatus(LunaTopPillStatus.idle);
    _scheduleMaintenance(conversationId);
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
    final timer = Timer(Duration(milliseconds: ms), pending.complete);
    _segmentTimers.add(timer);
    await pending.future;
    _segmentTimers.remove(timer);
    if (identical(_segmentDeliveryCompleter, pending)) {
      _segmentDeliveryCompleter = null;
    }
    return _isCurrentReply(conversationId, gen);
  }

  Future<void> _deliverReplySegments({
    required String conversationId,
    required int gen,
    required List<String> segments,
    required ImmersiveModeConfigDto immersive,
    bool keepStatusActive = false,
    RecallDirectiveDto? recall,
    String? replyToMessageId,
  }) async {
    if (!_isCurrentReply(conversationId, gen) || segments.isEmpty) return;

    final draft = LunaDirectiveSanitizer.sanitizeAssistantVisibleText(
      recall?.draft ?? '',
    );
    final recallIndex = draft.isEmpty ? null : recall?.precedingSegments;
    final transitionMs = MediaQuery.disableAnimationsOf(context)
        ? 160
        : LunaChatFeed.recallMotion.inMilliseconds + 48;
    for (int i = 0; i < segments.length; i++) {
      final segment = segments[i];
      if (i > 0) {
        final next = i == recallIndex ? draft : segment;
        final delay = (next.runes.length * immersive.charDelayMs).clamp(
          280,
          3000,
        );
        if (!await _waitForReplySegment(conversationId, gen, delay)) return;
      }
      final replyTo = i == 0
          ? _validAiReplySource(conversationId, replyToMessageId)
          : null;
      if (i != recallIndex) {
        _appendAiBubble(conversationId, segment, replyToMessageId: replyTo);
        continue;
      }

      final holdMs = (760 + draft.runes.length * 24).clamp(900, 1480);
      final sentAt = DateTime.now().millisecondsSinceEpoch;
      final draftBubble = LunaChatMessage(
        id: 'msg_${++_messageSeq}',
        sender: LunaMessageSender.ai,
        text: draft,
        sentAtMs: sentAt,
      );
      final correction = LunaChatMessage(
        id: 'msg_${++_messageSeq}',
        sender: LunaMessageSender.ai,
        text: segment,
        sentAtMs: sentAt + holdMs + transitionMs,
        replyToMessageId: replyTo,
      );
      // Commit the outcome before the preview so interruption restores both rows together.
      _recallPreview = (draft: draftBubble, correctionId: correction.id);
      _appendAiMessages(conversationId, [
        draftBubble.copyWith(
          text: '',
          recall: (text: draft, atMs: sentAt + holdMs),
        ),
        correction,
      ]);
      if (!await _waitForReplySegment(conversationId, gen, holdMs)) return;
      setState(
        () => _recallPreview = (draft: null, correctionId: correction.id),
      );
      if (!await _waitForReplySegment(conversationId, gen, transitionMs)) {
        return;
      }
      setState(() => _recallPreview = null);
    }

    if (!keepStatusActive) {
      _setAiTyping(false);
      _scheduleMaintenance(conversationId);
    }
  }

  RecallHistoryDto? _recallHistory(List<LunaChatMessage> history) {
    final now = DateTime.now().millisecondsSinceEpoch;
    const recentWindowMs = 30 * 60 * 1000;
    int? lastRecall;
    int recent = 0;
    int userTurns = 0;
    bool inUserTurn = false;
    bool latestTurn = true;
    for (final message in history.reversed) {
      if (message.isUser) {
        if (latestTurn && message.hasPhotos) return null;
        if (!inUserTurn && lastRecall == null) userTurns++;
      } else {
        latestTurn = false;
      }
      if (message.recall case final recall?) {
        lastRecall ??= recall.atMs;
        if (now - recall.atMs <= recentWindowMs) recent++;
      }
      inUserTurn = message.isUser;
    }
    return RecallHistoryDto(
      userTurnsSinceRecall: userTurns,
      secondsSinceRecall: lastRecall == null
          ? null
          : math.max(0, (now - lastRecall) ~/ 1000),
      recentRecalls: recent,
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

  void _startLiveCompletion({
    required String conversationId,
    required int gen,
    required CharacterCardDto card,
    required ImmersiveModeConfigDto immersive,
    required int? requestId,
    required LunaOutgoingMessage fallbackOutgoing,
  }) {
    _runDetached(
      _dispatchLiveCompletion(
        conversationId: conversationId,
        gen: gen,
        card: card,
        immersive: immersive,
        requestId: requestId,
        fallbackOutgoing: fallbackOutgoing,
      ).whenComplete(() {
        LunaRustBridge.cancelRequest(requestId);
        if (_replyRequest == requestId) _replyRequest = null;
      }),
      LunaEvent.chatFailed,
      onFailure: () {
        if (!mounted ||
            gen != _replyGen ||
            _activeConversationId != conversationId) {
          return;
        }
        _typingRhythm.stop();
        if (_recallPreview != null) setState(() => _recallPreview = null);
        _setAiTyping(false);
        showLunaToast(context, '回复生成失败，请重试', isError: true);
      },
    );
  }

  Future<void> _dispatchLiveCompletion({
    required String conversationId,
    required int gen,
    required CharacterCardDto card,
    required ImmersiveModeConfigDto immersive,
    required int? requestId,
    required LunaOutgoingMessage fallbackOutgoing,
  }) async {
    if (!mounted ||
        gen != _replyGen ||
        _activeConversationId != conversationId) {
      return;
    }
    _typingRhythm.begin();
    final List<LunaChatMessage> allMessages =
        _messagesByConversation[conversationId] ?? const <LunaChatMessage>[];
    final int startIdx = await _memoryPromptStart(
      conversationId,
      card.id,
      allMessages,
    );
    if (!_isCurrentReply(conversationId, gen)) return;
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
      if (body.isEmpty && images.isEmpty) continue;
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
      turns.add(
        ChatTurnInput(
          role: role,
          content: mergedText,
          images: mergedImages,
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
        : fallbackOutgoing.text;

    if (turns.isNotEmpty) {
      _runDetached(
        _planTypingRhythm(
          conversationId: conversationId,
          gen: gen,
          cardId: card.id,
          requestId: requestId,
          turns: turns,
        ),
        LunaEvent.backgroundFailed,
        onFailure: () {
          if (_isCurrentReply(conversationId, gen)) {
            _typingRhythm.apply(ReplyTypingRhythm.steady);
          }
        },
      );
    }
    final ChatReplyResultDto? live = await LunaRustBridge.sendLiveChatMessage(
      messages: turns,
      conversationId: conversationId,
      retainedStart: startIdx,
      recallHistory: immersive.enabled ? _recallHistory(allMessages) : null,
      cardId: card.id,
      requestId: requestId,
    );

    if (!mounted ||
        gen != _replyGen ||
        _activeConversationId != conversationId) {
      return;
    }

    if (live == null) {
      _typingRhythm.stop();
      // Offline / unconfigured fallback (preserves headless widget-test behavior).
      final String simulated = _buildSimulatedReply(fallbackOutgoing);
      final List<String> segments = immersive.enabled
          ? LunaRustBridge.splitImmersiveReply(
              simulated,
              removePunctuation: immersive.removePunctuation,
            )
          : <String>[simulated];
      await _deliverReplySegments(
        conversationId: conversationId,
        gen: gen,
        segments: segments,
        immersive: immersive,
      );
      return;
    }

    if (!live.ok) {
      _typingRhythm.stop();
      _setAiTyping(false);
      showLunaToast(context, live.errorMessage, isError: true);
      return;
    }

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
          useImg2Img: fallbackOutgoing.photos.isNotEmpty,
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
    if (hasImageTask || segments.isEmpty) {
      _typingRhythm.stop();
    } else {
      await _typingRhythm.finish();
      if (!_isCurrentReply(conversationId, gen)) return;
    }

    // Apply optional AI emoji reaction onto the user's latest key message.
    final String? reaction = live.reactionEmoji;
    if (reaction != null && reaction.trim().isNotEmpty) {
      _applyReactionToLatestUserBubble(conversationId, reaction);
    }

    Future<void>? deliveryFuture;
    if (segments.isNotEmpty) {
      RecallDirectiveDto? recall;
      if (live.recallDirective case final plan?
          when immersive.enabled && !hasImageTask) {
        final before = plan.precedingSegments;
        if (before < cleanedSegments.length &&
            cleanedSegments.skip(before).any((s) => s.isNotEmpty)) {
          recall = RecallDirectiveDto(
            draft: plan.draft,
            precedingSegments: cleanedSegments
                .take(before)
                .where((s) => s.isNotEmpty)
                .length,
          );
        }
      }
      if (!hasImageTask && (segments.length > 1 || recall != null)) {
        _setAiTyping(true);
      }
      deliveryFuture = _deliverReplySegments(
        conversationId: conversationId,
        gen: gen,
        segments: segments,
        immersive: immersive,
        keepStatusActive: hasImageTask,
        recall: recall,
        replyToMessageId: live.replyToMessageId,
      );
    } else if (!hasImageTask) {
      _setAiTyping(false);
    }

    if (hasImageTask) {
      await _fulfillImageDirective(
        conversationId: conversationId,
        gen: gen,
        directive: imageDirective,
        immersive: immersive,
        waitForTextDelivery: deliveryFuture,
        postImageSegments: postImageSegments,
        replyToMessageId: segments.isEmpty ? live.replyToMessageId : null,
      );
    } else {
      await deliveryFuture;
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

  void _handleSend(LunaOutgoingMessage message) {
    if (_historyLoadFailed) return;
    final String trimmedText = message.text.trim();
    if (trimmedText.isEmpty && message.photos.isEmpty) return;
    if (!_historyHydrated) {
      _runDetached(
        _historyReady.then((_) {
          if (mounted) _handleSend(message);
        }),
        LunaEvent.storageFailed,
      );
      return;
    }

    final conversation = _conversation(_activeConversationId);
    final boundCardId = conversation?.characterCardId;
    final card = boundCardId == null
        ? LunaRustBridge.activeCharacterCard
        : LunaRustBridge.characterCard(boundCardId);
    if (card == null) {
      showLunaToast(context, '该会话的角色卡已删除，请新建对话', isError: true);
      return;
    }
    _cancelPendingReply();

    final String singleLine = trimmedText.replaceAll('\n', ' ').trim();
    final String titleSource = singleLine.isNotEmpty ? singleLine : '图片对话';
    final List<int> titleRunes = titleSource.runes.toList(growable: false);
    final String summaryTitle = titleRunes.length > 26
        ? '${String.fromCharCodes(titleRunes.take(26))}…'
        : titleSource;

    final String userMessageId = 'msg_${++_messageSeq}';
    final String? replyTo = message.replyToMessageId;
    final bool quoteInConversation =
        replyTo != null &&
        (_messagesByConversation[_activeConversationId]?.any(
              (source) => source.id == replyTo,
            ) ??
            false);
    final sentAt = DateTime.now();
    final LunaChatMessage userMessage = LunaChatMessage(
      id: userMessageId,
      sender: LunaMessageSender.user,
      text: trimmedText,
      photos: message.photos,
      sentAtMs: sentAt.millisecondsSinceEpoch,
      localDate: sentAt.toIso8601String().substring(0, 10),
      replyToMessageId: quoteInConversation ? replyTo : null,
    );

    late final String targetConversationId;
    setState(() {
      _replyToMessageId = null;
      if (_activeConversationId == null) {
        _conversationSeq++;
        final String newId = 'chat_$_conversationSeq';
        _activeConversationId = newId;
        _conversationEntryMessageId = userMessageId;
        _conversations.insert(
          0,
          LunaConversationSummary(
            id: newId,
            title: summaryTitle,
            characterCardId: card.id,
          ),
        );
      }
      if (conversation != null && boundCardId == null) {
        final index = _conversations.indexOf(conversation);
        _conversations[index] = conversation.copyWith(characterCardId: card.id);
      }
      targetConversationId = _activeConversationId!;
      final List<LunaChatMessage> current =
          _messagesByConversation[targetConversationId] ??
          const <LunaChatMessage>[];
      _messagesByConversation[targetConversationId] =
          List<LunaChatMessage>.unmodifiable(<LunaChatMessage>[
            ...current,
            userMessage,
          ]);
    });
    _persistChatHistory();
    if (message.photos.isNotEmpty) {
      _runDetached(
        _promoteMessagePhotosPermanently(
          conversationId: targetConversationId,
          messageId: userMessageId,
          photos: message.photos,
        ),
        LunaEvent.storageFailed,
      );
    }

    final immersive = LunaRustBridge.immersiveFor(card.id);
    final bool useLiveApi = LunaRustBridge.isLiveProviderReady;
    final int gen = ++_replyGen;
    if (useLiveApi) {
      final requestId = _replyRequest = LunaRustBridge.beginRequest();
      final int mergeDelayMs = (immersive.enabled && immersive.mergeSendEnabled)
          ? immersive.mergeSendDelayMs.clamp(500, 10000)
          : 0;
      void dispatch() => _startLiveCompletion(
        conversationId: targetConversationId,
        gen: gen,
        card: card,
        immersive: immersive,
        requestId: requestId,
        fallbackOutgoing: message,
      );
      if (mergeDelayMs > 0) {
        _mergeSendTimer = Timer(Duration(milliseconds: mergeDelayMs), () {
          _mergeSendTimer = null;
          dispatch();
        });
      } else {
        dispatch();
      }
    } else {
      _setAiTyping(true);
      final String replyText = _buildSimulatedReply(message);
      final int delayMs = (immersive.enabled && immersive.mergeSendEnabled)
          ? immersive.mergeSendDelayMs.clamp(500, 10000)
          : 520;
      _replyTimer = Timer(Duration(milliseconds: delayMs), () {
        _replyTimer = null;
        if (!mounted ||
            gen != _replyGen ||
            _activeConversationId != targetConversationId) {
          return;
        }
        final List<String> segments = immersive.enabled
            ? LunaRustBridge.splitImmersiveReply(
                replyText,
                removePunctuation: immersive.removePunctuation,
              )
            : <String>[replyText];
        _runDetached(
          _deliverReplySegments(
            conversationId: targetConversationId,
            gen: gen,
            segments: segments,
            immersive: immersive,
          ),
          LunaEvent.chatFailed,
        );
      });
    }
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
    final conversationCardId = _conversation(_activeConversationId)
        ?.characterCardId;
    final List<LunaChatMessage> activeMessages = _activeConversationId == null
        ? const <LunaChatMessage>[]
        : (_messagesByConversation[_activeConversationId] ??
              const <LunaChatMessage>[]);

    final replySource = _replyToMessageId == null
        ? null
        : activeMessages
              .where((message) => message.id == _replyToMessageId)
              .firstOrNull;
    final preview = _recallPreview;
    final feedMessages =
        preview != null && activeMessages.lastOrNull?.id == preview.correctionId
        ? <LunaChatMessage>[
            ...activeMessages.take(activeMessages.length - 2),
            preview.draft ?? activeMessages[activeMessages.length - 2],
          ]
        : activeMessages;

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
                child: ValueListenableBuilder<PersonaLibraryDto>(
                  valueListenable: LunaRustBridge.personaLibrary,
                  builder: (context, _, _) => LunaChatFeed(
                    conversationId: _activeConversationId,
                    conversationEntryMessageId: _conversationEntryMessageId,
                    characterDisplayName: LunaRustBridge.displayNameFor(
                      conversationCardId,
                    ),
                    messages: feedMessages,
                    pendingRecallMessageId: preview?.draft?.id,
                    onReply: _quoteMessage,
                    replyPreviewVisible: replySource != null,
                    inputBarHeightListenable: _inputBarVisibleHeight,
                    suppressNextEntranceAnimation: _suppressFeedEntranceOnce,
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
                    onSend: _historyLoadFailed ? null : _handleSend,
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
              child: const LunaMenuBarsGlyph(size: 20.0),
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
              child: ValueListenableBuilder<PersonaLibraryDto>(
                valueListenable: LunaRustBridge.personaLibrary,
                builder: (BuildContext context, PersonaLibraryDto _, _) {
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
                          final name = LunaRustBridge.displayNameFor(
                            conversationCardId,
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
              child: const LunaNewChatGlyph(size: 20.0),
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
