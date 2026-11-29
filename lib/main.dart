import 'dart:async';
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
import 'package:luna/services/luna_directive_sanitizer.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/context_compaction.dart';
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

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  configureLunaSystemUi();
  // Pre-warm both Impeller optical shaders in parallel with widget tree build.
  unawaited(LiquidGlassShaderCache.preloadAll());
  runApp(const LunaApp());
  WidgetsBinding.instance.addPostFrameCallback((_) {
    if (kDebugMode) {
      debugPrint(
        '[Luna] Impeller ImageFilter.shader supported: '
        '${ui.ImageFilter.isShaderFilterSupported}',
      );
    }
    unawaited(LunaRustBridge.ensureInitialized());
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
  final Map<String, String> _rollingSummaryByConversation = <String, String>{};
  final Map<String, int> _compactedTailStartByConversation = <String, int>{};
  final Set<String> _compactingConversations = <String>{};
  final Set<String> _ingestingMemoryConversations = <String>{};
  final Map<String, LunaEncodedPhoto> _encodedPhotoCache =
      <String, LunaEncodedPhoto>{};
  int _encodedPhotoCacheBytes = 0;
  late final Future<void> _historyReady;
  bool _historyHydrated = false;
  final ValueNotifier<double> _inputBarVisibleHeight = ValueNotifier<double>(
    56.0,
  );
  String? _activeConversationId;
  String? _conversationEntryMessageId;
  int _conversationSeq = 0;
  int _messageSeq = 0;
  int _replySeq = 0;
  int _replyGen = 0;
  Timer? _replyTimer;
  Timer? _mergeSendTimer;
  final List<Timer> _segmentTimers = <Timer>[];
  Completer<void>? _segmentDeliveryCompleter;

  bool _sidebarTargetOpen = false;
  bool _isPhotoMenuOpen = false;
  bool _shouldInterceptBack = false;
  bool _isAiTyping = false;
  bool _suppressFeedEntranceOnce = false;
  LunaTopPillStatus _topPillStatus = LunaTopPillStatus.idle;
  String? _dynamicStatusText;
  int _sidebarAnimGen = 0;

  void _setTopPillStatus(
    LunaTopPillStatus next, {
    String? customStatusText,
    bool keepCustomText = false,
  }) {
    final bool typing = next != LunaTopPillStatus.idle;
    final String? nextCustom = next == LunaTopPillStatus.idle
        ? null
        : (customStatusText ?? (keepCustomText ? _dynamicStatusText : null));
    if (_topPillStatus == next &&
        _isAiTyping == typing &&
        _dynamicStatusText == nextCustom) {
      return;
    }
    if (!mounted) {
      _topPillStatus = next;
      _isAiTyping = typing;
      _dynamicStatusText = nextCustom;
      return;
    }
    setState(() {
      _topPillStatus = next;
      _isAiTyping = typing;
      _dynamicStatusText = nextCustom;
    });
  }

  Future<void> _refreshDynamicStatusHint({
    required String conversationId,
    required int gen,
    required String userMessage,
    required bool isPhotoIntent,
    required bool isGifIntent,
  }) async {
    final String? hint = await LunaRustBridge.fetchLiveStatusHint(
      userMessage: userMessage,
      isPhotoIntent: isPhotoIntent,
      isGifIntent: isGifIntent,
    );
    if (!mounted ||
        gen != _replyGen ||
        _activeConversationId != conversationId ||
        _topPillStatus == LunaTopPillStatus.idle ||
        hint == null ||
        hint.isEmpty) {
      return;
    }
    setState(() => _dynamicStatusText = hint);
  }

  void _setAiTyping(bool value) {
    _setTopPillStatus(
      value ? LunaTopPillStatus.typing : LunaTopPillStatus.idle,
    );
  }

  static final RegExp _photoIntentRegex = RegExp(
    r'(看.{0,4}(你|样子|自拍|照片|穿搭|长相)|发.{0,4}(照片|自拍|图|动图|gif)|拍一张|来一张|画一张|画个|画幅|生图|改成.{0,8}风|换个风格|动图|\bgif\b|\bselfie\b|\bphoto\b|\bpicture\b)',
    caseSensitive: false,
  );

  static final RegExp _gifIntentRegex = RegExp(
    r'(动图|动态图|表情包动图|\bgif\b|animated\s+gif)',
    caseSensitive: false,
  );

  bool _looksLikePhotoOrGifRequest(String text) {
    final String clean = text.trim();
    if (clean.isEmpty) return false;
    return _photoIntentRegex.hasMatch(clean);
  }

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
    _historyReady = _hydratePersistedChatHistory().whenComplete(() {
      _historyHydrated = true;
    });
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (_historyHydrated && state == AppLifecycleState.paused) {
      // Mutations already enqueue a save. Retry an interrupted write without
      // capturing a second snapshot on each lifecycle transition.
      unawaited(LunaChatStorage.flushPending());
    }
  }

  LunaChatHistorySnapshot _captureHistorySnapshot() {
    return LunaChatHistorySnapshot(
      conversations: List<LunaConversationSummary>.unmodifiable(_conversations),
      messagesByConversation: Map<String, List<LunaChatMessage>>.unmodifiable(
        _messagesByConversation,
      ),
      rollingSummaryByConversation: Map<String, String>.unmodifiable(
        _rollingSummaryByConversation,
      ),
      compactedTailStartByConversation: Map<String, int>.unmodifiable(
        _compactedTailStartByConversation,
      ),
      activeConversationId: _activeConversationId,
      conversationSeq: _conversationSeq,
      messageSeq: _messageSeq,
    );
  }

  Future<bool> _persistChatHistory({bool discardBackup = false}) =>
      LunaChatStorage.save(
        _captureHistorySnapshot(),
        discardBackup: discardBackup,
      );

  Future<void> _hydratePersistedChatHistory() async {
    final LunaChatHistorySnapshot? saved = await LunaChatStorage.load();
    if (!mounted || saved == null || saved.isEmpty) return;
    setState(() {
      _suppressFeedEntranceOnce = true;
      // Sends and new-chat actions wait for this single initial snapshot, so
      // restored sequence numbers are known before allocating any new ID.
      _conversations.addAll(saved.conversations);
      _resortConversations();
      _messagesByConversation.addAll(saved.messagesByConversation);
      _rollingSummaryByConversation.addAll(saved.rollingSummaryByConversation);
      _compactedTailStartByConversation.addAll(
        saved.compactedTailStartByConversation,
      );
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
    _cancelPendingReply();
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

  void _cancelPendingReply() {
    _replyGen++;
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
    _setAiTyping(false);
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

  void _startNewChat() {
    if (!_historyHydrated) {
      unawaited(
        _historyReady.then((_) {
          if (mounted) _startNewChat();
        }),
      );
      return;
    }
    _cancelPendingReply();
    FocusManager.instance.primaryFocus?.unfocus();
    _inputBarKey.currentState?.resetForNewChat();
    setState(() {
      _activeConversationId = null;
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
      _conversationEntryMessageId = null;
    });
    _persistChatHistory();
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
    setState(() {
      _conversations.removeAt(idx);
      _messagesByConversation.remove(id);
      _rollingSummaryByConversation.remove(id);
      _compactedTailStartByConversation.remove(id);
      if (_activeConversationId == id) {
        _cancelPendingReply();
        _activeConversationId = null;
      }
    });
    for (final LunaChatMessage message in deletedMessages) {
      for (final LunaPickedPhoto photo in message.photos) {
        _removeCachedPhoto(photo.path);
      }
    }
    unawaited(
      _persistChatHistory(discardBackup: true).then((bool saved) async {
        if (saved) {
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

  void _handleDraftChanged(String text) {
    if (!LunaRustBridge.appSettings.value.autoSaveDraft) return;
    LunaRustBridge.syncDraft(text);
  }

  /// Automatically checks & compacts conversation context in Rust once token
  /// usage reaches the user's configured `contextThreshold` (default 80%).
  /// Completely silent — UI chat log remains untouched for the user to scroll.
  Future<void> _maybeCompactConversationSilently(String conversationId) async {
    if (_compactingConversations.contains(conversationId)) return;
    final List<LunaChatMessage> history =
        _messagesByConversation[conversationId] ?? const <LunaChatMessage>[];
    final int tailStart =
        (_compactedTailStartByConversation[conversationId] ?? 0).clamp(
          0,
          history.length,
        );
    if (history.length - tailStart < 8) return;
    _compactingConversations.add(conversationId);
    try {
      final List<ContextMessageDto> payload = history
          .skip(tailStart)
          .map(
            (LunaChatMessage m) => ContextMessageDto(
              role: m.isUser ? 'user' : 'assistant',
              content: m.isUser
                  ? m.text
                  : LunaDirectiveSanitizer.sanitizeAssistantVisibleText(m.text),
              imageCount: m.photos.length,
            ),
          )
          .toList(growable: false);
      final CompactionResultDto? result =
          await LunaRustBridge.runSilentContextCompaction(
            existingSummary:
                _rollingSummaryByConversation[conversationId] ?? '',
            messages: payload,
            useRemoteLlm: true,
          );
      if (mounted &&
          _messagesByConversation.containsKey(conversationId) &&
          result != null &&
          result.didCompact) {
        _rollingSummaryByConversation[conversationId] = result.rollingSummary;
        final int keepTail = result.retainedMessages.length;
        final int total = history.length;
        if (keepTail > 0 && total > keepTail) {
          _compactedTailStartByConversation[conversationId] = total - keepTail;
        }
        _persistChatHistory();
      }
    } finally {
      _compactingConversations.remove(conversationId);
    }
  }

  /// Silently distills new long-term facts, preferences, promises, and
  /// relational cues from the latest turns into the active character card's
  /// isolated memory vault (zero UI interruption).
  Future<void> _maybeIngestCharacterMemorySilently(
    String conversationId,
  ) async {
    if (_ingestingMemoryConversations.contains(conversationId)) return;
    final List<LunaChatMessage> history =
        _messagesByConversation[conversationId] ?? const <LunaChatMessage>[];
    if (history.length < 2) return;
    _ingestingMemoryConversations.add(conversationId);
    try {
      final int start = math.max(0, history.length - 6);
      final List<ContextMessageDto> recent = history
          .sublist(start)
          .map((LunaChatMessage m) {
            final String content = m.isUser
                ? m.text.trim()
                : LunaDirectiveSanitizer.sanitizeAssistantVisibleText(m.text);
            return ContextMessageDto(
              role: m.isUser ? 'user' : 'assistant',
              content: content,
              imageCount: m.photos.length,
            );
          })
          .where((ContextMessageDto m) => m.content.isNotEmpty)
          .toList(growable: false);
      if (recent.isEmpty) return;
      final String cardId = LunaRustBridge.activeCharacterCard.id;
      await LunaRustBridge.ingestDialogueMemory(
        cardId: cardId,
        turns: recent,
        useRemoteLlm: LunaRustBridge.isLiveProviderReady,
      );
    } finally {
      _ingestingMemoryConversations.remove(conversationId);
    }
  }

  void _appendAiBubble(String conversationId, String text) {
    if (!mounted || _activeConversationId != conversationId) return;
    final String clean = LunaDirectiveSanitizer.sanitizeAssistantVisibleText(
      text,
    );
    if (clean.isEmpty) return;
    final LunaChatMessage aiMessage = LunaChatMessage(
      id: 'msg_${++_messageSeq}',
      sender: LunaMessageSender.ai,
      text: clean,
    );
    setState(() {
      final List<LunaChatMessage> current =
          _messagesByConversation[conversationId] ?? const <LunaChatMessage>[];
      _messagesByConversation[conversationId] =
          List<LunaChatMessage>.unmodifiable(<LunaChatMessage>[
            ...current,
            aiMessage,
          ]);
    });
    _persistChatHistory();
  }

  void _appendAiPhotoBubble(String conversationId, LunaPickedPhoto photo) {
    if (!mounted || _activeConversationId != conversationId) return;
    final String messageId = 'msg_${++_messageSeq}';
    final LunaChatMessage aiPhotoMessage = LunaChatMessage(
      id: messageId,
      sender: LunaMessageSender.ai,
      photos: <LunaPickedPhoto>[photo],
    );
    setState(() {
      final List<LunaChatMessage> current =
          _messagesByConversation[conversationId] ?? const <LunaChatMessage>[];
      _messagesByConversation[conversationId] =
          List<LunaChatMessage>.unmodifiable(<LunaChatMessage>[
            ...current,
            aiPhotoMessage,
          ]);
    });
    _persistChatHistory();
    unawaited(
      _promoteMessagePhotosPermanently(
        conversationId: conversationId,
        messageId: messageId,
        photos: <LunaPickedPhoto>[photo],
      ),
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
    String? statusHint,
    Future<void>? waitForTextDelivery,
    List<String> postImageSegments = const <String>[],
  }) async {
    final String? cleanHint =
        (statusHint != null && statusHint.trim().isNotEmpty)
        ? statusHint.trim()
        : null;
    _setTopPillStatus(
      LunaTopPillStatus.searchingAlbum,
      customStatusText: cleanHint,
      keepCustomText: cleanHint == null,
    );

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
      _appendAiPhotoBubble(conversationId, savedPhoto);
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
            _deliverReplySegments(
              conversationId: conversationId,
              gen: gen,
              segments: postImageSegments,
              immersive: immersive,
              keepStatusActive: false,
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
    unawaited(_maybeIngestCharacterMemorySilently(conversationId));
    unawaited(_maybeCompactConversationSilently(conversationId));
  }

  /// Delivers 1 or more AI reply segments using Operit Waifu typing cadence:
  /// first segment emits immediately, subsequent segments space naturally by
  /// `clamp(charCount * charDelayMs, 280, 3000)` ms.
  Future<void> _deliverReplySegments({
    required String conversationId,
    required int gen,
    required List<String> segments,
    required ImmersiveModeConfigDto immersive,
    bool keepStatusActive = false,
  }) {
    if (!mounted ||
        gen != _replyGen ||
        _activeConversationId != conversationId ||
        segments.isEmpty) {
      return Future<void>.value();
    }

    _appendAiBubble(conversationId, segments.first);
    if (segments.length == 1) {
      if (!keepStatusActive) {
        _setAiTyping(false);
        unawaited(_maybeIngestCharacterMemorySilently(conversationId));
        unawaited(_maybeCompactConversationSilently(conversationId));
      }
      return Future<void>.value();
    }

    final Completer<void> deliveryCompleter = Completer<void>();
    _segmentDeliveryCompleter = deliveryCompleter;

    int cumulativeMs = 0;
    for (int i = 1; i < segments.length; i++) {
      final String seg = segments[i];
      final int delayMs = (seg.runes.length * immersive.charDelayMs).clamp(
        280,
        3000,
      );
      cumulativeMs += delayMs;
      final bool isLast = i == segments.length - 1;
      final Timer timer = Timer(Duration(milliseconds: cumulativeMs), () {
        if (!mounted ||
            gen != _replyGen ||
            _activeConversationId != conversationId) {
          if (!deliveryCompleter.isCompleted) {
            deliveryCompleter.complete();
          }
          return;
        }
        _appendAiBubble(conversationId, seg);
        if (isLast) {
          if (!deliveryCompleter.isCompleted) {
            deliveryCompleter.complete();
          }
          if (!keepStatusActive) {
            _setAiTyping(false);
            unawaited(_maybeIngestCharacterMemorySilently(conversationId));
            unawaited(_maybeCompactConversationSilently(conversationId));
          }
        }
      });
      _segmentTimers.add(timer);
    }
    return deliveryCompleter.future;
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

  Future<void> _dispatchLiveCompletion({
    required String conversationId,
    required int gen,
    required LunaOutgoingMessage fallbackOutgoing,
  }) async {
    final ImmersiveModeConfigDto immersive =
        LunaRustBridge.immersiveConfig.value;
    final List<LunaChatMessage> allMessages =
        _messagesByConversation[conversationId] ?? const <LunaChatMessage>[];
    final int startIdx =
        (_compactedTailStartByConversation[conversationId] ?? 0).clamp(
          0,
          allMessages.length,
        );
    final List<LunaChatMessage> window = allMessages.sublist(startIdx);

    // Budget up to the 4 most recent user images in the active window so
    // vision payloads stay crisp & fast while older turns don't bloat requests.
    const int maxVisionImagesInWindow = 4;
    final Map<String, List<ChatImageInput>> encodedByMessageId =
        <String, List<ChatImageInput>>{};
    int remainingImageBudget = maxVisionImagesInWindow;
    for (int i = window.length - 1; i >= 0 && remainingImageBudget > 0; i--) {
      final LunaChatMessage msg = window[i];
      if (!msg.isUser || msg.photos.isEmpty) continue;
      final List<ChatImageInput> msgImages = <ChatImageInput>[];
      for (final LunaPickedPhoto photo in msg.photos) {
        if (remainingImageBudget <= 0) break;
        final LunaEncodedPhoto? encoded = await _loadEncodedPhoto(photo);
        if (encoded != null) {
          msgImages.add(
            ChatImageInput(
              mimeType: encoded.mimeType,
              base64Data: encoded.base64Data,
            ),
          );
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
    for (final LunaChatMessage msg in window) {
      final String role = msg.isUser ? 'user' : 'assistant';
      final List<ChatImageInput> images =
          encodedByMessageId[msg.id] ?? const <ChatImageInput>[];
      final bool previousTurnIsSameRole =
          turns.isNotEmpty && turns.last.role == role;
      final String body = LunaDirectiveSanitizer.buildHistoryTurnBody(
        isUser: msg.isUser,
        rawText: msg.text,
        hasPhotos: msg.photos.isNotEmpty,
        hasEncodedImages: images.isNotEmpty,
        previousTurnIsSameRole: previousTurnIsSameRole,
      );
      if (body.isEmpty && images.isEmpty) continue;
      if (previousTurnIsSameRole) {
        final ChatTurnInput prev = turns.removeLast();
        final String mergedText = prev.content.isEmpty
            ? body
            : (body.isEmpty ? prev.content : '${prev.content}\n$body');
        final List<ChatImageInput> mergedImages = <ChatImageInput>[
          ...prev.images,
          ...images,
        ];
        turns.add(
          ChatTurnInput(role: role, content: mergedText, images: mergedImages),
        );
      } else {
        turns.add(ChatTurnInput(role: role, content: body, images: images));
      }
    }

    final String latestUserTurnText =
        turns.isNotEmpty && turns.last.role == 'user'
        ? turns.last.content
        : fallbackOutgoing.text;

    final ChatReplyResultDto? live = await LunaRustBridge.sendLiveChatMessage(
      messages: turns,
      compactedMemory: _rollingSummaryByConversation[conversationId] ?? '',
    );

    if (!mounted ||
        gen != _replyGen ||
        _activeConversationId != conversationId) {
      return;
    }

    if (live == null) {
      // Offline / unconfigured fallback (preserves headless widget-test behavior).
      final String simulated = _buildSimulatedReply(fallbackOutgoing);
      final List<String> segments = immersive.enabled
          ? LunaRustBridge.splitImmersiveReply(
              simulated,
              removePunctuation: immersive.removePunctuation,
            )
          : <String>[simulated];
      _deliverReplySegments(
        conversationId: conversationId,
        gen: gen,
        segments: segments,
        immersive: immersive,
      );
      return;
    }

    if (!live.ok) {
      _setAiTyping(false);
      showLunaToast(context, live.errorMessage, isError: true);
      return;
    }

    // Apply optional AI emoji reaction onto the user's latest key message.
    final String? reaction = live.reactionEmoji;
    if (reaction != null && reaction.trim().isNotEmpty) {
      _applyReactionToLatestUserBubble(conversationId, reaction);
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
        final String cardHint = LunaRustBridge.activeCharacterCard.description
            .trim();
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
    final String? liveStatusHint =
        (live.statusHint != null && live.statusHint!.trim().isNotEmpty)
        ? live.statusHint!.trim()
        : null;
    if (hasImageTask) {
      _setTopPillStatus(
        LunaTopPillStatus.searchingAlbum,
        customStatusText: liveStatusHint,
        keepCustomText: liveStatusHint == null,
      );
      if (liveStatusHint == null &&
          !_looksLikePhotoOrGifRequest(latestUserTurnText)) {
        unawaited(
          _refreshDynamicStatusHint(
            conversationId: conversationId,
            gen: gen,
            userMessage: latestUserTurnText,
            isPhotoIntent: true,
            isGifIntent: imageDirective.isGif,
          ),
        );
      }
    }

    final List<String> postImageSegments = live.postImageSegments
        .map(LunaDirectiveSanitizer.sanitizeAssistantVisibleText)
        .where((String s) => s.isNotEmpty)
        .toList(growable: false);
    final List<String> rawSegments = live.segments.isNotEmpty
        ? live.segments
        : (postImageSegments.isEmpty && live.replyText.trim().isNotEmpty
              ? <String>[live.replyText]
              : const <String>[]);
    final List<String> segments = <String>[
      ...rawSegments
          .map(LunaDirectiveSanitizer.sanitizeAssistantVisibleText)
          .where((String s) => s.isNotEmpty),
      if (!hasImageTask) ...postImageSegments,
    ];
    Future<void>? deliveryFuture;
    if (segments.isNotEmpty) {
      deliveryFuture = _deliverReplySegments(
        conversationId: conversationId,
        gen: gen,
        segments: segments,
        immersive: immersive,
        keepStatusActive: hasImageTask,
      );
    } else if (!hasImageTask) {
      _setAiTyping(false);
    }

    if (hasImageTask) {
      unawaited(
        _fulfillImageDirective(
          conversationId: conversationId,
          gen: gen,
          directive: imageDirective,
          immersive: immersive,
          statusHint: liveStatusHint,
          waitForTextDelivery: deliveryFuture,
          postImageSegments: postImageSegments,
        ),
      );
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
    final String trimmedText = message.text.trim();
    if (trimmedText.isEmpty && message.photos.isEmpty) return;
    if (!_historyHydrated) {
      unawaited(
        _historyReady.then((_) {
          if (mounted) _handleSend(message);
        }),
      );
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
    final LunaChatMessage userMessage = LunaChatMessage(
      id: userMessageId,
      sender: LunaMessageSender.user,
      text: trimmedText,
      photos: message.photos,
    );

    late final String targetConversationId;
    setState(() {
      if (_activeConversationId == null) {
        _conversationSeq++;
        final String newId = 'chat_$_conversationSeq';
        _activeConversationId = newId;
        _conversationEntryMessageId = userMessageId;
        _conversations.insert(
          0,
          LunaConversationSummary(id: newId, title: summaryTitle),
        );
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
      unawaited(
        _promoteMessagePhotosPermanently(
          conversationId: targetConversationId,
          messageId: userMessageId,
          photos: message.photos,
        ),
      );
    }

    final ImmersiveModeConfigDto immersive =
        LunaRustBridge.immersiveConfig.value;
    final bool useLiveApi = LunaRustBridge.isLiveProviderReady;
    final int gen = ++_replyGen;
    final bool showAlbumHint =
        useLiveApi &&
        LunaRustBridge.isImageProviderReady &&
        _looksLikePhotoOrGifRequest(trimmedText);
    final bool isGifHint = showAlbumHint && _looksLikeGifRequest(trimmedText);
    _setTopPillStatus(
      showAlbumHint
          ? LunaTopPillStatus.searchingAlbum
          : LunaTopPillStatus.typing,
    );

    if (useLiveApi) {
      // Concurrently ask the live Text LLM for a fresh, persona-aware short
      // status phrase so the top Liquid Glass pill morphs dynamically in text
      // & width instead of repeating hardcoded strings.
      unawaited(
        _refreshDynamicStatusHint(
          conversationId: targetConversationId,
          gen: gen,
          userMessage: trimmedText,
          isPhotoIntent: showAlbumHint,
          isGifIntent: isGifHint,
        ),
      );
      final int mergeDelayMs = (immersive.enabled && immersive.mergeSendEnabled)
          ? immersive.mergeSendDelayMs.clamp(500, 10000)
          : 0;
      if (mergeDelayMs > 0) {
        _mergeSendTimer = Timer(Duration(milliseconds: mergeDelayMs), () {
          _mergeSendTimer = null;
          unawaited(
            _dispatchLiveCompletion(
              conversationId: targetConversationId,
              gen: gen,
              fallbackOutgoing: message,
            ),
          );
        });
      } else {
        unawaited(
          _dispatchLiveCompletion(
            conversationId: targetConversationId,
            gen: gen,
            fallbackOutgoing: message,
          ),
        );
      }
    } else {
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
        _deliverReplySegments(
          conversationId: targetConversationId,
          gen: gen,
          segments: segments,
          immersive: immersive,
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
    final List<LunaChatMessage> activeMessages = _activeConversationId == null
        ? const <LunaChatMessage>[]
        : (_messagesByConversation[_activeConversationId] ??
              const <LunaChatMessage>[]);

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
                child: LunaChatFeed(
                  conversationId: _activeConversationId,
                  conversationEntryMessageId: _conversationEntryMessageId,
                  messages: activeMessages,
                  inputBarHeightListenable: _inputBarVisibleHeight,
                  suppressNextEntranceAnimation: _suppressFeedEntranceOnce,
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
                    onChanged: _handleDraftChanged,
                    onSend: _handleSend,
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
          // fluidly stretches into `对方正在输入中` while the AI is typing.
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
                          return LunaTopStatusLiquidPill(
                            key: LunaHomePage.topCenterCapsuleKey,
                            displayName: LunaRustBridge.activeDisplayName,
                            isTyping: _isAiTyping,
                            status: _topPillStatus,
                            customStatusText: _dynamicStatusText,
                            accentColor: Color(appearance.accentColor),
                            height: 44.0,
                            minWidth: 96.0,
                            maxWidth: maxPillW,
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
