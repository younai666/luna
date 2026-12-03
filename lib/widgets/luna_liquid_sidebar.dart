import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';

import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/widgets/luna_text_menu.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';

export 'package:luna/models/luna_chat_models.dart' show LunaConversationSummary;

/// Spring-driven liquid-wave sidebar overlay with curved Bezier liquid tension
/// and whole-sidebar blank-area tactile liquid cushion pressure feel.
///
/// Design & motion physics:
/// - Driven by physical spring momentum (zero slow ease-in stiffness).
/// - Leading right edge bows organically outward like liquid surface tension
///   while pouring in from the left (leading from the top-left button's height),
///   smoothly flattens with elastic settle when docked, and curves softly inward
///   like liquid suction when pulled/retracted closed.
/// - Pressing any blank region inside `0..drawerWidth` (outside `Luna`,
///   `自定义`, history rows, and `聊天`) produces a silky liquid cushion
///   compression & gentle right-edge Bezier flex with elastic spring rebound,
///   without ever closing the sidebar or interfering with swipes/scrolling.
/// - Zero per-frame layout/rebuild cost: static sidebar UI lives inside a cached
///   [RepaintBoundary], clipped by a cached hardware-accelerated Bezier path
///   with exact `shouldReclip` / `shouldRepaint` equality checks.
class LunaLiquidSidebarOverlay extends StatefulWidget {
  const LunaLiquidSidebarOverlay({
    super.key,
    required this.controller,
    required this.originRect,
    required this.conversations,
    required this.activeConversationId,
    required this.onClose,
    required this.onCustomizeTap,
    this.onPersonaTap,
    required this.onSettingsTap,
    required this.onConversationSelected,
    this.onTogglePinConversation,
    this.onRenameConversation,
    this.onToggleArchiveConversation,
    this.onDeleteConversation,
    required this.onNewChatTap,
    required this.onDragUpdate,
    required this.onDragEnd,
  });

  final AnimationController controller;
  final Rect originRect;
  final List<LunaConversationSummary> conversations;
  final String? activeConversationId;
  final VoidCallback onClose;
  final VoidCallback onCustomizeTap;
  final VoidCallback? onPersonaTap;
  final VoidCallback onSettingsTap;
  final ValueChanged<String> onConversationSelected;
  final ValueChanged<String>? onTogglePinConversation;
  final void Function(String id, String newTitle)? onRenameConversation;
  final ValueChanged<String>? onToggleArchiveConversation;
  final ValueChanged<String>? onDeleteConversation;
  final VoidCallback onNewChatTap;
  final ValueChanged<double> onDragUpdate;
  final ValueChanged<double> onDragEnd;

  static const Key sidebarPanelKey = Key('luna_liquid_sidebar');
  static const Key customizeItemKey = Key('luna_sidebar_customize');
  static const Key personaItemKey = Key('luna_sidebar_persona');
  static const Key settingsItemKey = Key('luna_sidebar_settings');
  static const Key newChatPillKey = Key('luna_sidebar_new_chat');
  static const Key scrimKey = Key('luna_sidebar_scrim');
  static const Key chatActionMenuKey = Key('luna_sidebar_chat_menu');
  static const Key archivedToggleKey = Key('luna_sidebar_archived_toggle');

  @override
  State<LunaLiquidSidebarOverlay> createState() =>
      _LunaLiquidSidebarOverlayState();
}

class _LunaLiquidSidebarOverlayState extends State<LunaLiquidSidebarOverlay>
    with TickerProviderStateMixin {
  static const SpringDescription _pressureReboundSpring = SpringDescription(
    mass: 1.0,
    stiffness: 360.0,
    damping: 19.0,
  );
  static const Tolerance _pressureTolerance = Tolerance(
    distance: 0.003,
    velocity: 0.015,
  );

  static const double _navIslandRadius = 20.0;

  // Restrained, tasteful OLED rose-crimson warning tone (never garish neon red).
  static const Color _mutedDeleteRed = Color(0xFFC96873);
  static const SpringDescription _menuOpenSpring = SpringDescription(
    mass: 1.0,
    stiffness: 330.0,
    damping: 21.5,
  );
  static const SpringDescription _menuCloseSpring = SpringDescription(
    mass: 1.0,
    stiffness: 430.0,
    damping: 34.0,
  );

  late final AnimationController _pillPressController;
  late final AnimationController _settingsPressController;
  late final AnimationController _settingsSpinController;
  late final AnimationController _pressureController;
  late final AnimationController _chatMenuController;
  late Listenable _overlayAnimation;
  late Listenable _settingsButtonAnimation;

  LunaConversationSummary? _menuConversation;
  Rect _menuAnchorRect = Rect.zero;
  bool _chatMenuOpen = false;
  int _chatMenuGen = 0;
  bool _showArchived = false;
  AnimationController? _archiveReveal;
  final GlobalKey _stackRootKey = GlobalKey();

  // Lazily-built history list + scroll-aware OLED edge fades (bit 1: content
  // above, bit 2: content below). Only the two fade slivers rebuild on scroll.
  final ScrollController _historyScrollController = ScrollController();
  final ValueNotifier<int> _historyEdges = ValueNotifier<int>(0);
  bool _historyEdgeSyncScheduled = false;

  double _settingsBaseAngle = 0.0;

  double _lastValue = 0.0;
  int _lastTrackUs = 0;
  double _smoothedVelocity = 0.0;
  bool _isDragging = false;
  bool _isVisible = false;

  // Tracks pointers that originated on interactive/brand controls so blank-area
  // liquid pressure never triggers on top of them.
  final Set<int> _excludedPointerIds = <int>{};
  int? _activePressurePointer;
  Offset _pressStartLocal = Offset.zero;
  Offset _pressLocal = Offset.zero;
  double _pressNormX = 0.5;
  double _pressNormY = 0.5;
  bool _pressurePressed = false;
  int _pressureGen = 0;

  // Cached wave path so static open frames allocate zero Path objects and
  // trigger zero redundant clips/repaints.
  _LiquidWaveSpec? _cachedSpec;
  Path _cachedPath = Path();
  // Open edge-only path (right corners + liquid curve) for the specular rim so
  // the hairline never traces the screen-flush top/left/bottom borders.
  Path _cachedRimPath = Path();

  @override
  void initState() {
    super.initState();
    _pillPressController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 240),
    );
    _settingsPressController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 180),
    );
    _settingsSpinController = AnimationController.unbounded(
      vsync: this,
      value: 0.0,
    );
    _pressureController = AnimationController.unbounded(
      vsync: this,
      value: 0.0,
    );
    _chatMenuController = AnimationController.unbounded(
      vsync: this,
      value: 0.0,
    );
    _lastValue = widget.controller.value;
    _isVisible = _lastValue > 0.006;
    widget.controller.addListener(_trackDirection);
    _overlayAnimation = Listenable.merge(<Listenable>[
      widget.controller,
      _pressureController,
    ]);
    _settingsButtonAnimation = Listenable.merge(<Listenable>[
      _settingsPressController,
      _settingsSpinController,
    ]);
  }

  @override
  void didUpdateWidget(covariant LunaLiquidSidebarOverlay oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.removeListener(_trackDirection);
      _lastValue = widget.controller.value;
      _isVisible = _lastValue > 0.006;
      widget.controller.addListener(_trackDirection);
      _overlayAnimation = Listenable.merge(<Listenable>[
        widget.controller,
        _pressureController,
      ]);
    }
  }

  void _trackDirection() {
    final double current = widget.controller.value;
    final int nowUs = DateTime.now().microsecondsSinceEpoch;
    if (current <= 0.006 ||
        (!_isDragging &&
            (current >= 0.994 || !widget.controller.isAnimating))) {
      _smoothedVelocity = 0.0;
      _lastValue = current;
      _lastTrackUs = nowUs;
    } else {
      final double dtSec = _lastTrackUs == 0
          ? 0.016
          : ((nowUs - _lastTrackUs) / 1000000.0).clamp(0.004, 0.064);
      final double instVel = ((current - _lastValue) / dtSec).clamp(
        -12.0,
        12.0,
      );
      // Smooth low-pass velocity filter so slow dragging and mid-drag direction
      // reversals never cause discontinuous liquid-edge snapping or flicker.
      final double alpha = _isDragging ? 0.18 : 0.28;
      _smoothedVelocity =
          _smoothedVelocity + (instVel - _smoothedVelocity) * alpha;
      _lastValue = current;
      _lastTrackUs = nowUs;
    }
    final bool nowVisible = current > 0.006;
    if (!nowVisible) {
      _isDragging = false;
      _activePressurePointer = null;
      _excludedPointerIds.clear();
      _pressurePressed = false;
      _pressureGen++;
      if (_chatMenuOpen || _menuConversation != null) {
        _chatMenuOpen = false;
        _menuConversation = null;
        _chatMenuController.value = 0.0;
      }
      if (_pressureController.value != 0.0 || _pressureController.isAnimating) {
        _pressureController.value = 0.0;
      }
    }
    if (nowVisible != _isVisible) {
      setState(() {
        _isVisible = nowVisible;
      });
    }
  }

  void _markExcludedPointer(PointerDownEvent event) {
    _excludedPointerIds.add(event.pointer);
  }

  void _handlePanelPointerDown(
    PointerDownEvent event,
    double drawerWidth,
    double screenHeight,
  ) {
    if (_excludedPointerIds.contains(event.pointer)) {
      return;
    }
    if (widget.controller.value < 0.90 ||
        _isDragging ||
        (widget.controller.isAnimating && _smoothedVelocity < -0.4)) {
      return;
    }
    _activePressurePointer = event.pointer;
    _pressStartLocal = event.localPosition;
    _pressLocal = event.localPosition;
    _pressNormX = (event.localPosition.dx / drawerWidth).clamp(0.0, 1.0);
    _pressNormY = (event.localPosition.dy / screenHeight).clamp(0.0, 1.0);
    _activatePressure();
  }

  void _handlePanelPointerMove(PointerMoveEvent event) {
    if (event.pointer != _activePressurePointer) return;
    if ((event.localPosition - _pressStartLocal).distance > 12.0) {
      // User transitioned into swipe-left or list scroll; release cushion cleanly.
      _activePressurePointer = null;
      _releasePressure();
    }
  }

  void _handlePanelPointerEnd(int pointerId) {
    _excludedPointerIds.remove(pointerId);
    if (pointerId == _activePressurePointer) {
      _activePressurePointer = null;
      _releasePressure();
    }
  }

  void _activatePressure() {
    _pressurePressed = true;
    _pressureGen++;
    _pressureController.animateTo(
      1.0,
      duration: const Duration(milliseconds: 140),
      curve: Curves.easeOutCubic,
    );
  }

  void _releasePressure() {
    if (!_pressurePressed && _pressureController.value.abs() < 0.001) {
      return;
    }
    _pressurePressed = false;
    final int gen = ++_pressureGen;
    final double start = _pressureController.value.clamp(-0.25, 1.05);
    _pressureController
        .animateWith(
          SpringSimulation(
            _pressureReboundSpring,
            start,
            0.0,
            0.0,
            tolerance: _pressureTolerance,
          ),
        )
        .whenComplete(() {
          if (mounted &&
              gen == _pressureGen &&
              !_pressureController.isAnimating) {
            _pressureController.value = 0.0;
          }
        });
  }

  void _setPillPressed(bool pressed) {
    _pillPressController.animateTo(
      pressed ? 1.0 : 0.0,
      duration: Duration(milliseconds: pressed ? 100 : 300),
      curve: pressed ? Curves.easeOutCubic : Curves.elasticOut,
    );
  }

  bool _handleHistoryScrollNotification(Notification notification) {
    if (notification is ScrollNotification && notification.depth == 0) {
      _updateHistoryEdges(notification.metrics);
    } else if (notification is ScrollMetricsNotification &&
        notification.depth == 0) {
      _updateHistoryEdges(notification.metrics);
    }
    return false;
  }

  void _updateHistoryEdges(ScrollMetrics metrics) {
    if (metrics.axis != Axis.vertical || !metrics.hasContentDimensions) return;
    final int edges =
        (metrics.extentBefore > 1.0 ? 1 : 0) |
        (metrics.extentAfter > 1.0 ? 2 : 0);
    if (edges != _historyEdges.value) {
      _historyEdges.value = edges;
    }
  }

  void _openChatActionMenu(
    LunaConversationSummary item,
    BuildContext itemContext,
  ) {
    HapticFeedback.mediumImpact();
    final RenderBox? itemBox = itemContext.findRenderObject() as RenderBox?;
    final RenderBox? rootBox =
        _stackRootKey.currentContext?.findRenderObject() as RenderBox?;
    Rect anchor = const Rect.fromLTWH(16.0, 220.0, 220.0, 48.0);
    if (itemBox != null && rootBox != null) {
      final Offset topLeft = itemBox.localToGlobal(
        Offset.zero,
        ancestor: rootBox,
      );
      anchor = topLeft & itemBox.size;
    }
    setState(() {
      _menuConversation = item;
      _menuAnchorRect = anchor;
      _chatMenuOpen = true;
    });
    final int gen = ++_chatMenuGen;
    _chatMenuController
        .animateWith(
          SpringSimulation(
            _menuOpenSpring,
            0.0,
            1.0,
            2.4,
            tolerance: _pressureTolerance,
          ),
        )
        .whenComplete(() {
          if (mounted &&
              gen == _chatMenuGen &&
              _chatMenuOpen &&
              !_chatMenuController.isAnimating) {
            _chatMenuController.value = 1.0;
          }
        });
  }

  void _closeChatActionMenu() {
    if (!_chatMenuOpen && _menuConversation == null) return;
    _chatMenuOpen = false;
    final int gen = ++_chatMenuGen;
    final double start = _chatMenuController.value.clamp(0.0, 1.08);
    _chatMenuController
        .animateWith(
          SpringSimulation(
            _menuCloseSpring,
            start,
            0.0,
            -2.4,
            tolerance: _pressureTolerance,
          ),
        )
        .whenComplete(() {
          if (mounted && gen == _chatMenuGen && !_chatMenuOpen) {
            setState(() {
              _menuConversation = null;
              _chatMenuController.value = 0.0;
            });
          }
        });
  }

  Future<void> _showRenameDialog(LunaConversationSummary item) async {
    // The dialog body owns its TextEditingController so it is disposed only
    // after the reverse transition finishes (never while still attached).
    final String? renamed = await showGeneralDialog<String>(
      context: context,
      barrierDismissible: true,
      barrierLabel: '关闭重命名',
      barrierColor: const Color(0xBB000000),
      transitionDuration: const Duration(milliseconds: 280),
      transitionBuilder:
          (
            BuildContext ctx,
            Animation<double> anim,
            Animation<double> secondaryAnim,
            Widget child,
          ) {
            final curved = anim.drive(
              CurveTween(
                curve: anim.status == AnimationStatus.reverse
                    ? Curves.easeInCubic
                    : const Cubic(0.18, 1.04, 0.28, 1.0),
              ),
            );
            return FadeTransition(
              opacity: anim.drive(CurveTween(curve: Curves.easeOut)),
              child: ScaleTransition(
                scale: Tween<double>(begin: 0.88, end: 1.0).animate(curved),
                child: child,
              ),
            );
          },
      pageBuilder: (BuildContext dialogContext, _, _) {
        return _RenameConversationDialog(initialTitle: item.title);
      },
    );
    if (!mounted) return;
    if (renamed != null && renamed.isNotEmpty && renamed != item.title) {
      widget.onRenameConversation?.call(item.id, renamed);
    }
  }

  static const double _settingsTapTurnRad = 25.0 * math.pi / 180.0;
  static const SpringDescription _settingsSpinSpring = SpringDescription(
    mass: 1.0,
    stiffness: 320.0,
    damping: 18.0,
  );

  void _setSettingsPressed(bool pressed) {
    _settingsPressController.animateTo(
      pressed ? 1.0 : 0.0,
      duration: Duration(milliseconds: pressed ? 85 : 240),
      curve: pressed ? Curves.easeOutCubic : Curves.elasticOut,
    );
  }

  void _triggerSettingsSpin() {
    _settingsBaseAngle =
        (_settingsBaseAngle +
            _settingsSpinController.value * _settingsTapTurnRad) %
        (math.pi * 2.0);
    _settingsSpinController.value = 0.0;
    _settingsSpinController.animateWith(
      SpringSimulation(
        _settingsSpinSpring,
        0.0,
        1.0,
        0.0,
        tolerance: _pressureTolerance,
      ),
    );
  }

  @override
  void dispose() {
    widget.controller.removeListener(_trackDirection);
    _pillPressController.dispose();
    _settingsPressController.dispose();
    _historyScrollController.dispose();
    _historyEdges.dispose();
    _settingsSpinController.dispose();
    _pressureController.dispose();
    _chatMenuController.dispose();
    _archiveReveal?.dispose();
    super.dispose();
  }

  void _toggleArchived() {
    HapticFeedback.selectionClick();
    final reveal = _archiveReveal ??= AnimationController(vsync: this)
      ..addStatusListener((status) {
        if (status == AnimationStatus.dismissed && !_showArchived) {
          setState(() {});
        }
      });
    setState(() => _showArchived = !_showArchived);
    const duration = Duration(milliseconds: 280);
    const curve = Cubic(0.20, 0.96, 0.30, 1.0);
    if (_showArchived) {
      reveal.animateTo(1.0, duration: duration, curve: curve);
    } else {
      reveal.animateBack(0.0, duration: duration, curve: curve);
    }
  }

  _LiquidWaveSpec _computeWaveSpec({
    required double rawT,
    required double effectivePressure,
    required double drawerWidth,
    required double screenHeight,
  }) {
    final double t = rawT.clamp(0.0, 1.0);
    // Allow subtle ~2% physical spring overshoot past drawerWidth.
    final double baseEdgeX = (drawerWidth * rawT).clamp(
      0.0,
      drawerWidth + 14.0,
    );
    final double pressureIndent =
        4.5 * effectivePressure * (0.35 + 0.65 * _pressNormX);
    final double edgeX = (baseEdgeX - pressureIndent).clamp(
      0.0,
      drawerWidth + 14.0,
    );

    // Continuous velocity-coupled liquid tension bow on the leading right edge:
    // - Fast spring open: smooth outward liquid arc up to +42dp mid-pour.
    // - Fast spring close: gentle inward suction arc up to -26dp.
    // - Slow manual drag & direction reversals: smoothly proportional through 0dp
    //   (zero discontinuous +/-72dp snapping or flicker).
    final double waveEnv = math.sin(t * math.pi);
    final double vScaled = (_smoothedVelocity * 0.46).clamp(-4.0, 4.0);
    final double e2 = math.exp(2.0 * vScaled);
    final double dirCurve = (e2 - 1.0) / (e2 + 1.0); // smooth tanh in (-1, 1)
    final double maxBow = dirCurve >= 0.0 ? 42.0 : 26.0;
    final double baseBow = dirCurve * maxBow * waveEnv;
    final double pressureBow =
        9.0 * effectivePressure * (0.4 + 0.6 * _pressNormX);
    final double bow = baseBow + pressureBow;

    // Vertical apex leads near the top-left trigger button early on, then flows
    // evenly down the full height, blending toward the blank press point.
    final double startY = (widget.originRect.center.dy + 40.0).clamp(
      80.0,
      screenHeight * 0.35,
    );
    final double baseYPeak = ui.lerpDouble(startY, screenHeight * 0.44, t)!;
    final double pressTargetY = (_pressNormY * screenHeight).clamp(
      screenHeight * 0.16,
      screenHeight * 0.84,
    );
    final double yPeak = ui.lerpDouble(
      baseYPeak,
      pressTargetY,
      effectivePressure.abs().clamp(0.0, 1.0),
    )!;

    final double cornerR = math.min(26.0 * (t / 0.22).clamp(0.0, 1.0), edgeX);

    return _LiquidWaveSpec(
      edgeX: edgeX,
      bow: bow,
      yPeak: yPeak,
      cornerR: cornerR,
      screenHeight: screenHeight,
    );
  }

  Path _resolveWavePath(_LiquidWaveSpec spec) {
    if (_cachedSpec == spec) {
      return _cachedPath;
    }
    final double edgeX = spec.edgeX;
    final double bow = spec.bow;
    final double yPeak = spec.yPeak;
    final double cornerR = spec.cornerR;
    final double screenHeight = spec.screenHeight;

    final double topCtrlY = yPeak * 0.58;
    final double bottomCtrlY = yPeak + (screenHeight - yPeak) * 0.46;

    _cachedSpec = spec;
    _cachedPath = Path()
      ..moveTo(0.0, 0.0)
      ..lineTo(math.max(0.0, edgeX - cornerR), 0.0)
      ..quadraticBezierTo(edgeX, 0.0, edgeX, cornerR)
      ..cubicTo(
        edgeX + bow,
        topCtrlY,
        edgeX + bow * 0.78,
        bottomCtrlY,
        edgeX,
        screenHeight - cornerR,
      )
      ..quadraticBezierTo(
        edgeX,
        screenHeight,
        math.max(0.0, edgeX - cornerR),
        screenHeight,
      )
      ..lineTo(0.0, screenHeight)
      ..close();
    _cachedRimPath = Path()
      ..moveTo(math.max(0.0, edgeX - cornerR), 0.0)
      ..quadraticBezierTo(edgeX, 0.0, edgeX, cornerR)
      ..cubicTo(
        edgeX + bow,
        topCtrlY,
        edgeX + bow * 0.78,
        bottomCtrlY,
        edgeX,
        screenHeight - cornerR,
      )
      ..quadraticBezierTo(
        edgeX,
        screenHeight,
        math.max(0.0, edgeX - cornerR),
        screenHeight,
      );
    return _cachedPath;
  }

  @override
  Widget build(BuildContext context) {
    if (!_isVisible) {
      return const SizedBox.shrink();
    }

    final Size screenSize = MediaQuery.sizeOf(context);
    final EdgeInsets safePadding = MediaQuery.paddingOf(context);
    final double drawerWidth = math.min(screenSize.width * 0.785, 340.0);
    // Extra horizontal paint headroom so the outward liquid wave bow never clips.
    final double canvasWidth = math.min(drawerWidth + 56.0, screenSize.width);

    final Widget cachedSidebarContent = RepaintBoundary(
      child: SizedBox(
        key: LunaLiquidSidebarOverlay.sidebarPanelKey,
        width: drawerWidth,
        height: screenSize.height,
        child: _buildSidebarContent(safePadding),
      ),
    );

    final overlay = AnimatedBuilder(
      animation: _overlayAnimation,
      child: cachedSidebarContent,
      builder: (BuildContext context, Widget? child) {
        final double rawT = widget.controller.value;
        final double t = rawT.clamp(0.0, 1.0);
        if (t <= 0.006) {
          return const SizedBox.shrink();
        }

        final double pressEnv = ((t - 0.85) / 0.15).clamp(0.0, 1.0);
        final double effectivePressure =
            _pressureController.value.clamp(-0.25, 1.05) * pressEnv;
        final double pressureGlow = effectivePressure.clamp(0.0, 1.0);

        final _LiquidWaveSpec spec = _computeWaveSpec(
          rawT: rawT,
          effectivePressure: effectivePressure,
          drawerWidth: drawerWidth,
          screenHeight: screenSize.height,
        );
        final Path wavePath = _resolveWavePath(spec);

        // Gentle linear scrim (0 -> 0.24) so slowly dragging the sidebar never
        // causes steep brightness pulsing or crushes dark cocoa bubbles on OLED.
        final double scrimAlpha = t * 0.24;
        // Content glides seamlessly WITH the liquid wave instead of popping in.
        final double contentSlideX = -drawerWidth * 0.34 * (1.0 - rawT);
        final double contentOpacity = ((t - 0.06) / 0.42).clamp(0.0, 1.0);

        // Delicate moving liquid sheen while flowing, settling to a quiet 0.10 hairline.
        final double rimAlpha =
            (0.10 + math.sin(t * math.pi) * 0.16 + 0.07 * pressureGlow).clamp(
              0.09,
              0.28,
            );

        final double cushionSx = 1.0 - 0.013 * effectivePressure;
        final double cushionSy = 1.0 - 0.005 * effectivePressure;
        final Matrix4 cushionMatrix = effectivePressure.abs() > 0.0005
            ? Matrix4.diagonal3Values(cushionSx, cushionSy, 1.0)
            : Matrix4.identity();

        return Stack(
          key: _stackRootKey,
          children: <Widget>[
            // 1. Tappable dark backdrop scrim (strictly outside 0..drawerWidth).
            Positioned.fill(
              child: GestureDetector(
                key: LunaLiquidSidebarOverlay.scrimKey,
                behavior: HitTestBehavior.opaque,
                onTap: widget.onClose,
                child: ColoredBox(color: Color.fromRGBO(0, 0, 0, scrimAlpha)),
              ),
            ),

            // 2. Curved liquid-wave sidebar visual layer (IgnorePointer on wave
            //    overhang so tapping anywhere right of drawerWidth hits scrim!).
            Positioned(
              left: 0.0,
              top: 0.0,
              width: canvasWidth,
              height: screenSize.height,
              child: IgnorePointer(
                child: CustomPaint(
                  painter: _LiquidWaveSurfacePainter(
                    spec: spec,
                    path: wavePath,
                    pressLocal: _pressLocal,
                    pressureGlow: pressureGlow,
                  ),
                  foregroundPainter: _LiquidWaveRimPainter(
                    spec: spec,
                    rimPath: _cachedRimPath,
                    rimAlpha: rimAlpha,
                  ),
                ),
              ),
            ),

            // 3. Interactive sidebar content, blank-area liquid pressure feel, and
            //    swipe-to-close gesture strictly opaque across 0..drawerWidth so
            //    tapping any blank space inside the panel NEVER hits the scrim.
            Positioned(
              left: 0.0,
              top: 0.0,
              width: drawerWidth,
              height: screenSize.height,
              child: Listener(
                behavior: HitTestBehavior.opaque,
                onPointerDown: (PointerDownEvent event) =>
                    _handlePanelPointerDown(
                      event,
                      drawerWidth,
                      screenSize.height,
                    ),
                onPointerMove: _handlePanelPointerMove,
                onPointerUp: (PointerUpEvent event) =>
                    _handlePanelPointerEnd(event.pointer),
                onPointerCancel: (PointerCancelEvent event) =>
                    _handlePanelPointerEnd(event.pointer),
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onHorizontalDragUpdate: (DragUpdateDetails details) {
                    if (!_isDragging) {
                      _isDragging = true;
                      _lastTrackUs = DateTime.now().microsecondsSinceEpoch;
                      _activePressurePointer = null;
                      _releasePressure();
                    }
                    widget.onDragUpdate(details.delta.dx / drawerWidth);
                  },
                  onHorizontalDragEnd: (DragEndDetails details) {
                    _isDragging = false;
                    widget.onDragEnd(details.primaryVelocity ?? 0.0);
                  },
                  onHorizontalDragCancel: () {
                    if (_isDragging) {
                      _isDragging = false;
                      widget.onDragEnd(0.0);
                    }
                  },
                  child: ClipPath(
                    clipper: _LiquidWaveClipper(spec: spec, path: wavePath),
                    child: Align(
                      alignment: Alignment.topLeft,
                      child: FadeTransition(
                        opacity: AlwaysStoppedAnimation<double>(contentOpacity),
                        child: Transform.translate(
                          offset: Offset(contentSlideX, 0.0),
                          child: Transform(
                            alignment: Alignment(-1.0, _pressNormY * 2.0 - 1.0),
                            transform: cushionMatrix,
                            child: child,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),

            // 4. Fluid liquid-droplet conversation context capsule menu on long-press.
            if (_menuConversation != null)
              _buildChatActionMenuOverlay(
                screenSize: screenSize,
                safePadding: safePadding,
                drawerWidth: drawerWidth,
              ),
          ],
        );
      },
    );
    return LunaBackdropStyle(
      solidColor: LunaBackdropStyle.solidColorOf(context),
      adaptiveGlass: false,
      child: overlay,
    );
  }

  Widget _buildChatActionMenuOverlay({
    required Size screenSize,
    required EdgeInsets safePadding,
    required double drawerWidth,
  }) {
    final LunaConversationSummary item = _menuConversation!;
    const double menuWidth = 176.0;
    const double menuHeight = 188.0;
    const double gap = 8.0;

    final double spaceBelow =
        screenSize.height - safePadding.bottom - _menuAnchorRect.bottom - 16.0;
    final bool placeAbove = spaceBelow < menuHeight + gap;
    final double targetTop = placeAbove
        ? math.max(
            safePadding.top + 16.0,
            _menuAnchorRect.top - menuHeight - gap,
          )
        : math.min(
            screenSize.height - safePadding.bottom - menuHeight - 16.0,
            _menuAnchorRect.bottom + gap,
          );
    final double targetLeft = ((drawerWidth - menuWidth) * 0.5).clamp(
      14.0,
      math.max(14.0, drawerWidth - menuWidth - 14.0),
    );

    return Positioned.fill(
      child: Stack(
        children: <Widget>[
          Positioned.fill(
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: _closeChatActionMenu,
              child: AnimatedBuilder(
                animation: _chatMenuController,
                builder: (BuildContext context, _) {
                  final double a =
                      (_chatMenuController.value.clamp(0.0, 1.0) * 0.34);
                  return ColoredBox(color: Color.fromRGBO(0, 0, 0, a));
                },
              ),
            ),
          ),
          AnimatedBuilder(
            animation: _chatMenuController,
            builder: (BuildContext context, Widget? menuChild) {
              final double rawT = _chatMenuController.value;
              final double t = rawT.clamp(0.0, 1.12);
              final double clampedT = rawT.clamp(0.0, 1.0);
              final double sx = ui.lerpDouble(0.74, 1.0, t)!;
              final double sy = ui.lerpDouble(0.32, 1.0, t)!;
              final double dy = (placeAbove ? 18.0 : -18.0) * (1.0 - clampedT);
              final double opacity = ((clampedT - 0.04) / 0.36).clamp(0.0, 1.0);
              final double radius = ui.lerpDouble(34.0, 22.0, clampedT)!;

              return Positioned(
                left: targetLeft,
                top: targetTop + dy,
                width: menuWidth,
                child: FadeTransition(
                  opacity: AlwaysStoppedAnimation<double>(opacity),
                  child: Transform(
                    alignment: placeAbove
                        ? Alignment.bottomCenter
                        : Alignment.topCenter,
                    transform: Matrix4.diagonal3Values(
                      sx.clamp(0.5, 1.08),
                      sy.clamp(0.2, 1.08),
                      1.0,
                    ),
                    child: ClipRRect(
                      borderRadius: BorderRadius.circular(radius),
                      child: menuChild,
                    ),
                  ),
                ),
              );
            },
            child: Container(
              key: LunaLiquidSidebarOverlay.chatActionMenuKey,
              decoration: BoxDecoration(
                color: const Color(0xF7111113),
                borderRadius: BorderRadius.circular(22.0),
                // Transparent hairline keeps the original 0.85dp content inset;
                // the visible rim is the specular gradient foreground below.
                border: Border.all(color: const Color(0x00FFFFFF), width: 0.85),
                boxShadow: const <BoxShadow>[
                  BoxShadow(
                    color: Color(0x9E000000),
                    blurRadius: 30.0,
                    offset: Offset(0.0, 12.0),
                  ),
                ],
              ),
              foregroundDecoration: const _GlassIslandRimDecoration(
                radius: 22.0,
                rimAlpha: 0.26,
              ),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  _ChatMenuActionRow(
                    icon: const LunaGlyph.pin(
                      size: 17.5,
                      color: LunaColors.pureWhite,
                    ),
                    label: item.isPinned ? '取消置顶' : '置顶',
                    color: LunaColors.pureWhite,
                    onTap: () {
                      _closeChatActionMenu();
                      widget.onTogglePinConversation?.call(item.id);
                    },
                  ),
                  const LunaGlassCardDivider(),
                  _ChatMenuActionRow(
                    icon: const LunaGlyph.rename(
                      size: 17.5,
                      color: LunaColors.pureWhite,
                    ),
                    label: '重命名',
                    color: LunaColors.pureWhite,
                    onTap: () {
                      _closeChatActionMenu();
                      _showRenameDialog(item);
                    },
                  ),
                  const LunaGlassCardDivider(),
                  _ChatMenuActionRow(
                    icon: const LunaGlyph.archive(
                      size: 17.5,
                      color: LunaColors.pureWhite,
                    ),
                    label: item.isArchived ? '取消归档' : '归档对话',
                    color: LunaColors.pureWhite,
                    onTap: () {
                      _closeChatActionMenu();
                      widget.onToggleArchiveConversation?.call(item.id);
                    },
                  ),
                  const LunaGlassCardDivider(),
                  _ChatMenuActionRow(
                    icon: const LunaGlyph.trash(
                      size: 17.5,
                      color: _mutedDeleteRed,
                    ),
                    label: '删除对话',
                    color: _mutedDeleteRed,
                    onTap: () {
                      _closeChatActionMenu();
                      widget.onDeleteConversation?.call(item.id);
                    },
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildSidebarContent(EdgeInsets safePadding) {
    return Padding(
      padding: EdgeInsets.fromLTRB(
        0.0,
        safePadding.top + 18.0,
        0.0,
        safePadding.bottom + 20.0,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          // 1. Plump, rounded, cute pure-white `Luna` wordmark (strictly no search icon).
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 22.0),
            child: Listener(
              behavior: HitTestBehavior.translucent,
              onPointerDown: _markExcludedPointer,
              child: const LunaGlyph.wordmark(height: 25.0),
            ),
          ),

          const SizedBox(height: 22.0),

          // 2. `自定义` + `人设` rows grouped on one pure-black OLED glass
          //    island (same 10dp gutters, row paddings and heights as before;
          //    the island, rim and centered hairline are paint-only).
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10.0),
            child: CustomPaint(
              painter: const _GlassIslandPainter(
                radius: _navIslandRadius,
                fillAlpha: 0.045,
                rimAlpha: 0.15,
                splitAtHalf: true,
              ),
              child: ClipRRect(
                borderRadius: BorderRadius.circular(_navIslandRadius),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    _SidebarNavRow(
                      itemKey: LunaLiquidSidebarOverlay.customizeItemKey,
                      glyph: const LunaGlyph.customize(size: 20.0),
                      label: '自定义',
                      onPointerDown: _markExcludedPointer,
                      onTap: widget.onCustomizeTap,
                    ),
                    _SidebarNavRow(
                      itemKey: LunaLiquidSidebarOverlay.personaItemKey,
                      glyph: const LunaGlyph.persona(
                        size: 20.0,
                        color: LunaColors.pureWhite,
                      ),
                      label: '人设',
                      onPointerDown: _markExcludedPointer,
                      onTap: () => widget.onPersonaTap?.call(),
                    ),
                  ],
                ),
              ),
            ),
          ),

          const Padding(
            padding: EdgeInsets.fromLTRB(20.0, 12.0, 20.0, 10.0),
            child: Divider(
              height: 1.0,
              thickness: 0.7,
              color: Color(0x17FFFFFF),
            ),
          ),

          // 3. Conversation history list (`对话历史记录`) with long-press fluid capsule menu.
          Expanded(child: _buildConversationHistoryList()),

          const SizedBox(height: 12.0),

          // 4. Bottom bar: Sakura Pink `聊天` capsule on left, icon-only settings gear on right.
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 20.0),
            child: Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              crossAxisAlignment: CrossAxisAlignment.center,
              children: <Widget>[
                Listener(
                  behavior: HitTestBehavior.translucent,
                  onPointerDown: _markExcludedPointer,
                  child: Semantics(
                    button: true,
                    label: '聊天',
                    child: GestureDetector(
                      key: LunaLiquidSidebarOverlay.newChatPillKey,
                      behavior: HitTestBehavior.opaque,
                      onTapDown: (_) => _setPillPressed(true),
                      onTapUp: (_) => _setPillPressed(false),
                      onTapCancel: () => _setPillPressed(false),
                      onTap: () {
                        HapticFeedback.lightImpact();
                        widget.onNewChatTap();
                      },
                      child: AnimatedBuilder(
                        animation: _pillPressController,
                        builder: (BuildContext context, Widget? child) {
                          final double p = _pillPressController.value;
                          final double sx = 1.0 - 0.06 * p;
                          final double sy = 1.0 + 0.04 * p;
                          return Transform(
                            alignment: Alignment.center,
                            transform: Matrix4.diagonal3Values(sx, sy, 1.0),
                            child: child,
                          );
                        },
                        child: ValueListenableBuilder<AppearanceConfigDto>(
                          valueListenable: LunaRustBridge.appearanceConfig,
                          builder:
                              (
                                BuildContext context,
                                AppearanceConfigDto cfg,
                                _,
                              ) {
                                final Color accent = Color(cfg.accentColor);
                                final Color fg =
                                    accent.computeLuminance() > 0.72
                                    ? LunaColors.pureBlack
                                    : LunaColors.pureWhite;
                                return Container(
                                  height: 48.0,
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 22.0,
                                  ),
                                  decoration: BoxDecoration(
                                    borderRadius: BorderRadius.circular(24.0),
                                    gradient: LinearGradient(
                                      begin: Alignment.topCenter,
                                      end: Alignment.bottomCenter,
                                      colors: <Color>[
                                        Color.lerp(
                                          accent,
                                          LunaColors.pureWhite,
                                          0.16,
                                        )!,
                                        accent,
                                        Color.lerp(
                                          accent,
                                          LunaColors.pureBlack,
                                          0.08,
                                        )!,
                                      ],
                                      stops: const <double>[0.0, 0.55, 1.0],
                                    ),
                                    border: Border.all(
                                      color: const Color(0x33FFFFFF),
                                      width: 0.6,
                                    ),
                                    boxShadow: <BoxShadow>[
                                      BoxShadow(
                                        color: accent.withValues(alpha: 0.30),
                                        blurRadius: 20.0,
                                        spreadRadius: -4.0,
                                        offset: const Offset(0.0, 6.0),
                                      ),
                                    ],
                                  ),
                                  child: Row(
                                    mainAxisSize: MainAxisSize.min,
                                    children: <Widget>[
                                      LunaGlyph.newChat(size: 19.0, color: fg),
                                      const SizedBox(width: 9.0),
                                      Text(
                                        '聊天',
                                        style: TextStyle(
                                          color: fg,
                                          fontSize: 16.0,
                                          fontWeight: FontWeight.w600,
                                          height: 1.1,
                                          letterSpacing: 0.4,
                                        ),
                                      ),
                                    ],
                                  ),
                                );
                              },
                        ),
                      ),
                    ),
                  ),
                ),
                Listener(
                  behavior: HitTestBehavior.translucent,
                  onPointerDown: _markExcludedPointer,
                  child: Semantics(
                    button: true,
                    label: '设置',
                    child: Material(
                      color: Colors.transparent,
                      shape: const CircleBorder(),
                      clipBehavior: Clip.antiAlias,
                      child: InkWell(
                        key: LunaLiquidSidebarOverlay.settingsItemKey,
                        customBorder: const CircleBorder(),
                        onTapDown: (_) => _setSettingsPressed(true),
                        onTapUp: (_) => _setSettingsPressed(false),
                        onTapCancel: () => _setSettingsPressed(false),
                        onTap: () {
                          HapticFeedback.selectionClick();
                          _triggerSettingsSpin();
                          widget.onSettingsTap();
                        },
                        splashColor: const Color(0x1CFFFFFF),
                        highlightColor: const Color(0x14FFFFFF),
                        child: SizedBox.square(
                          dimension: 48.0,
                          child: Center(
                            child: AnimatedBuilder(
                              animation: _settingsButtonAnimation,
                              builder: (BuildContext context, Widget? child) {
                                final double p = _settingsPressController.value;
                                final double scale = 1.0 - 0.08 * p;
                                final double angle =
                                    _settingsBaseAngle +
                                    _settingsSpinController.value *
                                        _settingsTapTurnRad;
                                return Transform.scale(
                                  scale: scale,
                                  child: Transform.rotate(
                                    angle: angle,
                                    child: child,
                                  ),
                                );
                              },
                              child: const LunaGlyph.settingsGear(size: 27.0),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildConversationHistoryList() {
    final List<LunaConversationSummary> activeList =
        <LunaConversationSummary>[];
    final List<LunaConversationSummary> archivedList =
        <LunaConversationSummary>[];
    final Map<String, int> activeIndexById = <String, int>{};
    for (final LunaConversationSummary conversation in widget.conversations) {
      if (conversation.isArchived) {
        archivedList.add(conversation);
      } else {
        activeIndexById[conversation.id] = activeList.length;
        activeList.add(conversation);
      }
    }

    if (activeList.isEmpty && archivedList.isEmpty) {
      return const Padding(
        padding: EdgeInsets.symmetric(horizontal: 22.0, vertical: 14.0),
        child: Text(
          '暂无对话记录',
          style: TextStyle(
            color: Color(0x47FFFFFF),
            fontSize: 14.5,
            fontWeight: FontWeight.w400,
          ),
        ),
      );
    }

    final bool hasArchived = archivedList.isNotEmpty;
    final int activeCount = activeList.length;
    final reveal = _archiveReveal;
    final showArchiveList =
        hasArchived && reveal != null && (_showArchived || reveal.isAnimating);
    const ValueKey<String> archivedToggleSlotKey = ValueKey<String>(
      '__luna_archived_toggle_slot',
    );

    // Sync edge fades once the (re)built list has real scroll metrics.
    if (!_historyEdgeSyncScheduled) {
      _historyEdgeSyncScheduled = true;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        _historyEdgeSyncScheduled = false;
        if (mounted && _historyScrollController.hasClients) {
          _updateHistoryEdges(_historyScrollController.position);
        }
      });
    }

    final Widget list = CustomScrollView(
      controller: _historyScrollController,
      physics: const BouncingScrollPhysics(),
      semanticChildCount:
          activeCount +
          (hasArchived ? 1 : 0) +
          (_showArchived ? archivedList.length : 0),
      slivers: [
        SliverPadding(
          padding: const EdgeInsets.symmetric(horizontal: 10.0, vertical: 4.0),
          sliver: SliverMainAxisGroup(
            slivers: [
              SliverList.builder(
                itemCount: activeCount + (hasArchived ? 1 : 0),
                findChildIndexCallback: (key) => switch (key) {
                  _ when key == archivedToggleSlotKey =>
                    hasArchived ? activeCount : null,
                  ValueKey<String>(:final value) => activeIndexById[value],
                  _ => null,
                },
                itemBuilder: (context, index) {
                  if (index < activeCount) {
                    return _buildConversationRow(activeList[index]);
                  }
                  return Column(
                    key: archivedToggleSlotKey,
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      const SizedBox(height: 8.0),
                      Listener(
                        behavior: HitTestBehavior.translucent,
                        onPointerDown: _markExcludedPointer,
                        child: InkWell(
                          key: LunaLiquidSidebarOverlay.archivedToggleKey,
                          borderRadius: BorderRadius.circular(12.0),
                          splashColor: const Color(0x16FFFFFF),
                          highlightColor: const Color(0x0EFFFFFF),
                          onTap: _toggleArchived,
                          child: Padding(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 14.0,
                              vertical: 10.0,
                            ),
                            child: Row(
                              children: <Widget>[
                                const LunaGlyph.archive(
                                  size: 15.5,
                                  color: Color(0x78FFFFFF),
                                ),
                                const SizedBox(width: 9.0),
                                Text(
                                  '已归档 (${archivedList.length})',
                                  style: const TextStyle(
                                    color: Color(0x78FFFFFF),
                                    fontSize: 13.0,
                                    fontWeight: FontWeight.w500,
                                  ),
                                ),
                                const Spacer(),
                                AnimatedRotation(
                                  turns: _showArchived ? 0.25 : 0.0,
                                  duration: const Duration(milliseconds: 260),
                                  curve: const Cubic(0.20, 0.96, 0.30, 1.0),
                                  child: const LunaGlyph.chevronRight(
                                    size: 13.5,
                                    color: Color(0x66FFFFFF),
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ],
                  );
                },
              ),
              if (showArchiveList)
                _ArchiveRevealSliver(
                  progress: reveal,
                  showRows: _showArchived,
                  child: SliverList(
                    delegate: SliverChildBuilderDelegate(
                      (context, index) =>
                          _buildConversationRow(archivedList[index]),
                      childCount: archivedList.length,
                      semanticIndexOffset: activeCount + 1,
                    ),
                  ),
                ),
            ],
          ),
        ),
      ],
    );

    // Pure-black gradient slivers over the pure-black surface fade rows into
    // the divider / bottom bar without any saveLayer or ShaderMask cost.
    return NotificationListener<Notification>(
      onNotification: _handleHistoryScrollNotification,
      child: Stack(
        fit: StackFit.expand,
        children: <Widget>[
          list,
          Positioned(
            left: 0.0,
            right: 0.0,
            top: 0.0,
            height: 18.0,
            child: _HistoryEdgeFade(
              edges: _historyEdges,
              mask: 1,
              begin: Alignment.topCenter,
              end: Alignment.bottomCenter,
            ),
          ),
          Positioned(
            left: 0.0,
            right: 0.0,
            bottom: 0.0,
            height: 22.0,
            child: _HistoryEdgeFade(
              edges: _historyEdges,
              mask: 2,
              begin: Alignment.bottomCenter,
              end: Alignment.topCenter,
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildConversationRow(LunaConversationSummary item) {
    final bool isActive = item.id == widget.activeConversationId;
    return _SidebarConversationRow(
      key: ValueKey<String>(item.id),
      item: item,
      isActive: isActive,
      onPointerDown: _markExcludedPointer,
      onTap: () => widget.onConversationSelected(item.id),
      onLongPress: (BuildContext rowContext) =>
          _openChatActionMenu(item, rowContext),
    );
  }
}

/// Reveals a lazy list from the top in the same viewport as the active rows.
class _ArchiveRevealSliver extends SingleChildRenderObjectWidget {
  const _ArchiveRevealSliver({
    required this.progress,
    required this.showRows,
    required super.child,
  });

  final Animation<double> progress;
  final bool showRows;

  @override
  _RenderArchiveRevealSliver createRenderObject(BuildContext context) =>
      _RenderArchiveRevealSliver(progress, showRows);

  @override
  void updateRenderObject(
    BuildContext context,
    _RenderArchiveRevealSliver renderObject,
  ) {
    renderObject
      ..progress = progress
      ..showRows = showRows;
  }
}

class _RenderArchiveRevealSliver extends RenderProxySliver {
  _RenderArchiveRevealSliver(this._progress, this._showRows);

  Animation<double> _progress;
  bool _showRows;
  double _fullExtent = 0;
  Rect? _clip;

  set progress(Animation<double> value) {
    if (_progress == value) return;
    if (attached) _progress.removeListener(markNeedsLayout);
    _progress = value;
    if (attached) _progress.addListener(markNeedsLayout);
    markNeedsLayout();
  }

  set showRows(bool value) {
    if (_showRows == value) return;
    _showRows = value;
    markNeedsLayout();
  }

  @override
  void attach(PipelineOwner owner) {
    super.attach(owner);
    _progress.addListener(markNeedsLayout);
  }

  @override
  void detach() {
    _progress.removeListener(markNeedsLayout);
    super.detach();
  }

  @override
  void performLayout() {
    if (_showRows) {
      super.performLayout();
      if (geometry!.scrollOffsetCorrection != null) return;
      _fullExtent = geometry!.scrollExtent;
      if (_progress.value == 1.0) {
        _clip = null;
        return;
      }
    }

    final extent = _fullExtent * _progress.value;
    final paint = calculatePaintOffset(constraints, from: 0, to: extent);
    final cache = calculateCacheOffset(constraints, from: 0, to: extent);
    _clip = _showRows
        ? Rect.fromLTWH(0, 0, constraints.crossAxisExtent, paint)
        : Rect.zero;
    geometry = SliverGeometry(
      scrollExtent: extent,
      paintExtent: paint,
      maxPaintExtent: extent,
      cacheExtent: cache,
      hitTestExtent: _showRows ? paint : 0.0,
      hasVisualOverflow: _showRows,
    );
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    final clip = _clip;
    if (clip == null) {
      super.paint(context, offset);
    } else if (_showRows && !clip.isEmpty) {
      context.pushClipRect(needsCompositing, offset, clip, super.paint);
    }
  }

  @override
  Rect? describeApproximatePaintClip(RenderObject child) => _clip;

  @override
  void visitChildrenForSemantics(RenderObjectVisitor visitor) {
    if (_showRows) super.visitChildrenForSemantics(visitor);
  }
}

class _ChatMenuActionRow extends StatelessWidget {
  const _ChatMenuActionRow({
    required this.icon,
    required this.label,
    required this.color,
    required this.onTap,
  });

  final Widget icon;
  final String label;
  final Color color;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return Material(
      color: Colors.transparent,
      child: InkWell(
        onTap: () {
          HapticFeedback.selectionClick();
          onTap();
        },
        splashColor: const Color(0x16FFFFFF),
        highlightColor: const Color(0x0EFFFFFF),
        child: SizedBox(
          height: 46.0,
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 18.0),
            child: Row(
              children: <Widget>[
                SizedBox(width: 20.0, child: Center(child: icon)),
                const SizedBox(width: 12.0),
                Expanded(
                  child: Text(
                    label,
                    style: TextStyle(
                      color: color,
                      fontSize: 14.5,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

@immutable
class _LiquidWaveSpec {
  const _LiquidWaveSpec({
    required this.edgeX,
    required this.bow,
    required this.yPeak,
    required this.cornerR,
    required this.screenHeight,
  });

  final double edgeX;
  final double bow;
  final double yPeak;
  final double cornerR;
  final double screenHeight;

  @override
  bool operator ==(Object other) {
    if (identical(this, other)) return true;
    return other is _LiquidWaveSpec &&
        other.edgeX == edgeX &&
        other.bow == bow &&
        other.yPeak == yPeak &&
        other.cornerR == cornerR &&
        other.screenHeight == screenHeight;
  }

  @override
  int get hashCode => Object.hash(edgeX, bow, yPeak, cornerR, screenHeight);
}

class _LiquidWaveClipper extends CustomClipper<Path> {
  const _LiquidWaveClipper({required this.spec, required this.path});

  final _LiquidWaveSpec spec;
  final Path path;

  @override
  Path getClip(Size size) => path;

  @override
  bool shouldReclip(covariant _LiquidWaveClipper oldClipper) =>
      oldClipper.spec != spec;
}

class _LiquidWaveSurfacePainter extends CustomPainter {
  const _LiquidWaveSurfacePainter({
    required this.spec,
    required this.path,
    required this.pressLocal,
    required this.pressureGlow,
  });

  final _LiquidWaveSpec spec;
  final Path path;
  final Offset pressLocal;
  final double pressureGlow;

  // Strictly opaque pure OLED black body (zero gradients, zero color banding)
  // so underlying chat never ghosts through and islands stay pixel-uniform.
  static final Paint _fillPaint = Paint()
    ..color = LunaColors.pureBlack
    ..isAntiAlias = true;
  static final Paint _sheenPaint = Paint()..isAntiAlias = true;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawPath(path, _fillPaint);

    // Press sheen: radial gradient filled directly through the wave path
    // (transparent past its radius) - no save/clipPath/restore per frame.
    if (pressureGlow > 0.002) {
      _sheenPaint.shader = ui.Gradient.radial(pressLocal, 128.0, <Color>[
        Color.fromRGBO(255, 255, 255, 0.045 * pressureGlow),
        const Color(0x00FFFFFF),
      ]);
      canvas.drawPath(path, _sheenPaint);
    }
  }

  @override
  bool shouldRepaint(covariant _LiquidWaveSurfacePainter oldDelegate) =>
      oldDelegate.spec != spec ||
      oldDelegate.pressureGlow != pressureGlow ||
      (pressureGlow > 0.002 && oldDelegate.pressLocal != pressLocal);
}

class _LiquidWaveRimPainter extends CustomPainter {
  const _LiquidWaveRimPainter({
    required this.spec,
    required this.rimPath,
    required this.rimAlpha,
  });

  final _LiquidWaveSpec spec;
  final Path rimPath;
  final double rimAlpha;

  static final Paint _rimPaint = Paint()
    ..style = PaintingStyle.stroke
    ..strokeWidth = 0.9
    ..isAntiAlias = true;

  @override
  void paint(Canvas canvas, Size size) {
    final double h = spec.screenHeight;
    if (h <= 0.0) return;
    // Single razor-clean specular hairline tracking the liquid apex along the
    // right edge only (zero wide halo banding on OLED black).
    final double peak = (spec.yPeak / h).clamp(0.08, 0.92);
    final Offset top = Offset.zero;
    final Offset bottom = Offset(0.0, h);
    final List<double> stops = <double>[0.0, peak, 1.0];
    final double hi = (rimAlpha * 1.4).clamp(0.0, 0.40);

    _rimPaint.shader = ui.Gradient.linear(top, bottom, <Color>[
      Color.fromRGBO(255, 255, 255, rimAlpha * 0.55),
      Color.fromRGBO(255, 255, 255, hi),
      Color.fromRGBO(255, 255, 255, rimAlpha * 0.5),
    ], stops);
    canvas.drawPath(rimPath, _rimPaint);
  }

  @override
  bool shouldRepaint(covariant _LiquidWaveRimPainter oldDelegate) =>
      oldDelegate.spec != spec || oldDelegate.rimAlpha != rimAlpha;
}

/// Shared paint routine for Luna's OLED glass islands: strictly uniform solid
/// obsidian interior (zero 8-bit gradient banding / color blocks on `#000000`),
/// directional specular hairline rim, and optional centered divider.
void _paintGlassIsland(
  Canvas canvas,
  Rect rect, {
  required double radius,
  required double fillAlpha,
  required double rimAlpha,
  bool splitAtHalf = false,
}) {
  if (rect.isEmpty) return;
  final RRect rrect = RRect.fromRectAndRadius(rect, Radius.circular(radius));
  if (fillAlpha > 0.001) {
    final Paint fill = Paint()
      ..isAntiAlias = true
      ..color = Color.fromRGBO(255, 255, 255, fillAlpha);
    canvas.drawRRect(rrect, fill);
  }
  if (rimAlpha > 0.001) {
    final Paint rim = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = 0.8
      ..isAntiAlias = true
      ..shader = ui.Gradient.linear(
        rect.topLeft,
        rect.bottomRight,
        <Color>[
          Color.fromRGBO(255, 255, 255, rimAlpha),
          Color.fromRGBO(255, 255, 255, rimAlpha * 0.28),
          Color.fromRGBO(255, 255, 255, rimAlpha * 0.58),
        ],
        const <double>[0.0, 0.55, 1.0],
      );
    canvas.drawRRect(rrect.deflate(0.4), rim);
  }
  if (splitAtHalf) {
    final double y = rect.center.dy;
    canvas.drawLine(
      Offset(rect.left + 18.0, y),
      Offset(rect.right - 18.0, y),
      Paint()
        ..color = const Color(0x16FFFFFF)
        ..strokeWidth = 0.7,
    );
  }
}

/// Static (0% idle cost) OLED glass island painted behind its child.
class _GlassIslandPainter extends CustomPainter {
  const _GlassIslandPainter({
    required this.radius,
    required this.fillAlpha,
    required this.rimAlpha,
    this.splitAtHalf = false,
  });

  final double radius;
  final double fillAlpha;
  final double rimAlpha;
  final bool splitAtHalf;

  @override
  void paint(Canvas canvas, Size size) {
    _paintGlassIsland(
      canvas,
      Offset.zero & size,
      radius: radius,
      fillAlpha: fillAlpha,
      rimAlpha: rimAlpha,
      splitAtHalf: splitAtHalf,
    );
  }

  @override
  bool shouldRepaint(covariant _GlassIslandPainter oldDelegate) =>
      oldDelegate.radius != radius ||
      oldDelegate.fillAlpha != fillAlpha ||
      oldDelegate.rimAlpha != rimAlpha ||
      oldDelegate.splitAtHalf != splitAtHalf;
}

/// Tactile conversation history row with springy press-squish feedback and a
/// smooth pure-monochrome OLED glass active highlight transition.
mixin _SidebarRowPress<T extends StatefulWidget> on State<T>, TickerProvider {
  late final AnimationController _press = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 180),
  );

  void _setPressed(bool pressed) {
    _press.animateTo(
      pressed ? 1.0 : 0.0,
      duration: Duration(milliseconds: pressed ? 85 : 240),
      curve: pressed ? Curves.easeOutCubic : Curves.elasticOut,
    );
  }

  Widget _withPressScale(Widget child) => AnimatedBuilder(
    animation: _press,
    child: child,
    builder: (context, child) => Transform.scale(
      scale: 1.0 - 0.032 * _press.value,
      alignment: Alignment.center,
      child: child,
    ),
  );

  @override
  void dispose() {
    _press.dispose();
    super.dispose();
  }
}

class _SidebarConversationRow extends StatefulWidget {
  const _SidebarConversationRow({
    super.key,
    required this.item,
    required this.isActive,
    required this.onPointerDown,
    required this.onTap,
    required this.onLongPress,
  });

  final LunaConversationSummary item;
  final bool isActive;
  final PointerDownEventListener onPointerDown;
  final VoidCallback onTap;
  final ValueChanged<BuildContext> onLongPress;

  @override
  State<_SidebarConversationRow> createState() =>
      _SidebarConversationRowState();
}

class _SidebarConversationRowState extends State<_SidebarConversationRow>
    with TickerProviderStateMixin, _SidebarRowPress<_SidebarConversationRow> {
  late final AnimationController _active = AnimationController(
    vsync: this,
    value: widget.isActive ? 1.0 : 0.0,
    duration: const Duration(milliseconds: 220),
  );

  @override
  void didUpdateWidget(covariant _SidebarConversationRow oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.isActive != widget.isActive) {
      _active.animateTo(
        widget.isActive ? 1.0 : 0.0,
        duration: const Duration(milliseconds: 220),
        curve: const Cubic(0.20, 0.96, 0.30, 1.0),
      );
    }
  }

  @override
  void dispose() {
    _active.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final LunaConversationSummary item = widget.item;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 2.0),
      child: Builder(
        builder: (BuildContext rowContext) {
          return Listener(
            behavior: HitTestBehavior.translucent,
            onPointerDown: widget.onPointerDown,
            child: _withPressScale(
              AnimatedBuilder(
                animation: _active,
                builder: (BuildContext context, Widget? child) {
                  final double a = _active.value.clamp(0.0, 1.0);
                  return CustomPaint(
                    painter: a > 0.002
                        ? _GlassIslandPainter(
                            radius: 14.0,
                            fillAlpha: 0.075 * a,
                            rimAlpha: 0.17 * a,
                          )
                        : null,
                    child: Material(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(14.0),
                      child: InkWell(
                        onTapDown: (_) => _setPressed(true),
                        onTapUp: (_) => _setPressed(false),
                        onTapCancel: () => _setPressed(false),
                        onTap: () {
                          HapticFeedback.selectionClick();
                          widget.onTap();
                        },
                        onLongPress: () {
                          _setPressed(false);
                          widget.onLongPress(rowContext);
                        },
                        borderRadius: BorderRadius.circular(14.0),
                        splashColor: const Color(0x16FFFFFF),
                        highlightColor: const Color(0x0EFFFFFF),
                        child: Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 14.0,
                            vertical: 13.0,
                          ),
                          child: Row(
                            children: <Widget>[
                              Expanded(
                                child: Text(
                                  item.title,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(
                                    color: Color.lerp(
                                      LunaColors.primaryText,
                                      LunaColors.pureWhite,
                                      a,
                                    ),
                                    fontSize: 15.5,
                                    fontWeight: widget.isActive
                                        ? FontWeight.w500
                                        : FontWeight.w400,
                                    height: 1.25,
                                  ),
                                ),
                              ),
                              AnimatedSwitcher(
                                duration: const Duration(milliseconds: 240),
                                switchInCurve: const Cubic(
                                  0.18,
                                  1.08,
                                  0.28,
                                  1.0,
                                ),
                                switchOutCurve: Curves.easeInCubic,
                                transitionBuilder:
                                    (Widget child, Animation<double> anim) {
                                      return FadeTransition(
                                        opacity: anim,
                                        child: ScaleTransition(
                                          scale: anim,
                                          child: child,
                                        ),
                                      );
                                    },
                                child: item.isPinned
                                    ? const Padding(
                                        key: ValueKey<String>('pin_on'),
                                        padding: EdgeInsets.only(left: 8.0),
                                        child: LunaGlyph.pin(
                                          size: 13.5,
                                          color: Color(0x78FFFFFF),
                                        ),
                                      )
                                    : const SizedBox.shrink(
                                        key: ValueKey<String>('pin_off'),
                                      ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  );
                },
              ),
            ),
          );
        },
      ),
    );
  }
}

/// Foreground specular rim decoration for floating island menus.
class _GlassIslandRimDecoration extends Decoration {
  const _GlassIslandRimDecoration({
    required this.radius,
    required this.rimAlpha,
  });

  final double radius;
  final double rimAlpha;

  @override
  BoxPainter createBoxPainter([VoidCallback? onChanged]) =>
      _GlassIslandRimBoxPainter(this);
}

class _GlassIslandRimBoxPainter extends BoxPainter {
  _GlassIslandRimBoxPainter(this.decoration);

  final _GlassIslandRimDecoration decoration;

  @override
  void paint(Canvas canvas, Offset offset, ImageConfiguration configuration) {
    final Size? size = configuration.size;
    if (size == null) return;
    _paintGlassIsland(
      canvas,
      offset & size,
      radius: decoration.radius,
      fillAlpha: 0.0,
      rimAlpha: decoration.rimAlpha,
    );
  }
}

/// Scroll-aware pure-black fade sliver at one end of the history list.
class _HistoryEdgeFade extends StatelessWidget {
  const _HistoryEdgeFade({
    required this.edges,
    required this.mask,
    required this.begin,
    required this.end,
  });

  final ValueListenable<int> edges;
  final int mask;
  final Alignment begin;
  final Alignment end;

  @override
  Widget build(BuildContext context) {
    return IgnorePointer(
      child: ValueListenableBuilder<int>(
        valueListenable: edges,
        builder: (BuildContext context, int value, Widget? child) {
          return AnimatedOpacity(
            opacity: (value & mask) != 0 ? 1.0 : 0.0,
            duration: const Duration(milliseconds: 180),
            curve: Curves.easeOut,
            child: child,
          );
        },
        child: DecoratedBox(
          decoration: BoxDecoration(
            gradient: LinearGradient(
              begin: begin,
              end: end,
              colors: const <Color>[Color(0xFF000000), Color(0x00000000)],
            ),
          ),
        ),
      ),
    );
  }
}

/// Primary sidebar navigation row (`自定义` / `人设`) with its own crisp
/// press-scale controller and elastic release.
class _SidebarNavRow extends StatefulWidget {
  const _SidebarNavRow({
    required this.itemKey,
    required this.glyph,
    required this.label,
    required this.onPointerDown,
    required this.onTap,
  });

  final Key itemKey;
  final Widget glyph;
  final String label;
  final PointerDownEventListener onPointerDown;
  final VoidCallback onTap;

  @override
  State<_SidebarNavRow> createState() => _SidebarNavRowState();
}

class _SidebarNavRowState extends State<_SidebarNavRow>
    with SingleTickerProviderStateMixin, _SidebarRowPress<_SidebarNavRow> {
  @override
  Widget build(BuildContext context) {
    return Listener(
      behavior: HitTestBehavior.translucent,
      onPointerDown: widget.onPointerDown,
      child: _withPressScale(
        Material(
          color: Colors.transparent,
          child: InkWell(
            key: widget.itemKey,
            onTapDown: (_) => _setPressed(true),
            onTapUp: (_) => _setPressed(false),
            onTapCancel: () => _setPressed(false),
            onTap: () {
              HapticFeedback.selectionClick();
              widget.onTap();
            },
            borderRadius: BorderRadius.circular(14.0),
            splashColor: const Color(0x1CFFFFFF),
            highlightColor: const Color(0x14FFFFFF),
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: 12.0,
                vertical: 12.0,
              ),
              child: Row(
                children: <Widget>[
                  widget.glyph,
                  const SizedBox(width: 14.0),
                  Text(
                    widget.label,
                    style: const TextStyle(
                      color: LunaColors.primaryText,
                      fontSize: 16.0,
                      fontWeight: FontWeight.w500,
                      letterSpacing: 0.2,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Rename dialog body that owns its [TextEditingController] lifecycle and
/// pre-selects the current title for one-gesture replacement.
class _RenameConversationDialog extends StatefulWidget {
  const _RenameConversationDialog({required this.initialTitle});

  final String initialTitle;

  @override
  State<_RenameConversationDialog> createState() =>
      _RenameConversationDialogState();
}

class _RenameConversationDialogState extends State<_RenameConversationDialog> {
  late final TextEditingController _ctrl =
      TextEditingController(text: widget.initialTitle)
        ..selection = TextSelection(
          baseOffset: 0,
          extentOffset: widget.initialTitle.length,
        );

  void _submit() {
    Navigator.of(context).pop(_ctrl.text.trim());
  }

  @override
  void dispose() {
    _ctrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Center(
      child: Dialog(
        backgroundColor: Colors.transparent,
        insetPadding: const EdgeInsets.symmetric(horizontal: 28.0),
        child: LiquidGlassCard(
          borderRadius: 26.0,
          rimIntensity: 0.62,
          frostStrength: 0.42,
          rimAngleRad: -0.35,
          padding: const EdgeInsets.fromLTRB(20.0, 20.0, 20.0, 16.0),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              const Text(
                '重命名对话',
                style: TextStyle(
                  color: LunaColors.pureWhite,
                  fontSize: 16.0,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const SizedBox(height: 12.0),
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 14.0,
                  vertical: 4.0,
                ),
                decoration: BoxDecoration(
                  color: const Color(0x14FFFFFF),
                  borderRadius: BorderRadius.circular(16.0),
                ),
                child: TextField(
                  contextMenuBuilder: buildLunaTextMenu,
                  controller: _ctrl,
                  autofocus: true,
                  maxLength: 36,
                  textInputAction: TextInputAction.done,
                  onSubmitted: (String value) {
                    _submit();
                  },
                  style: const TextStyle(
                    color: LunaColors.pureWhite,
                    fontSize: 14.5,
                  ),
                  decoration: const InputDecoration(
                    counterText: '',
                    border: InputBorder.none,
                    hintText: '输入对话名称…',
                    hintStyle: TextStyle(
                      color: Color(0x4AFFFFFF),
                      fontSize: 14.0,
                    ),
                  ),
                ),
              ),
              const SizedBox(height: 16.0),
              Row(
                children: <Widget>[
                  Expanded(
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onTap: () => Navigator.of(context).pop(),
                      child: Container(
                        height: 40.0,
                        alignment: Alignment.center,
                        decoration: BoxDecoration(
                          color: const Color(0x14FFFFFF),
                          borderRadius: BorderRadius.circular(20.0),
                        ),
                        child: const Text(
                          '取消',
                          style: TextStyle(
                            color: Color(0xAAFFFFFF),
                            fontSize: 14.0,
                            fontWeight: FontWeight.w500,
                          ),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(width: 10.0),
                  Expanded(
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onTap: () => _submit(),
                      child: Container(
                        height: 40.0,
                        alignment: Alignment.center,
                        decoration: BoxDecoration(
                          color: const Color(0x28FFFFFF),
                          borderRadius: BorderRadius.circular(20.0),
                        ),
                        child: const Text(
                          '确认',
                          style: TextStyle(
                            color: LunaColors.pureWhite,
                            fontSize: 14.0,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}
