import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/services.dart';

import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/widgets/luna_reply_excerpt.dart';
import 'package:luna/widgets/luna_text_menu.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_icons.dart';

class _InputRepaintNotifier extends ChangeNotifier {
  void tick() => notifyListeners();
}

/// Payload emitted when the user taps the Sakura Pink send button.
@immutable
class LunaOutgoingMessage {
  const LunaOutgoingMessage({
    required this.text,
    this.photos = const <LunaPickedPhoto>[],
    this.replyToMessageId,
  });

  final String text;
  final List<LunaPickedPhoto> photos;
  final String? replyToMessageId;

  LunaPickedPhoto? get photo => photos.isNotEmpty ? photos.first : null;
}

class _AttachedPhotoEntry {
  const _AttachedPhotoEntry({required this.id, required this.photo});

  final int id;
  final LunaPickedPhoto photo;
}

/// Low-overhead, GPU-accelerated Liquid Glass capsule typing bar with:
/// - Left plump rounded white `+` button that flows out a crystal liquid-glass
///   secondary mini-capsule (`照片` photo upload action) via a C2 cubic
///   smooth-minimum (`smin`) metaball bridge in `shaders/liquid_glass.frag`.
/// - Clean 3-row expanded composer layout when photos are attached:
///   1) Top horizontal photo preview strip (large rounded thumbnail cards with
///      circular translucent dark `×` dismiss badge tucked inside top-right)
///   2) Full-width multiline text input preserving focus seamlessly
///   3) Dedicated bottom toolbar with left `+` and right Sakura Pink `↑` send
/// - Right independent circular Sakura Pink (`#F973A8`) send button with a
///   plump rounded white upward arrow (`↑`) and bespoke liquid-launch animation.
class LiquidGlassInputBar extends StatefulWidget {
  const LiquidGlassInputBar({
    super.key,
    this.controller,
    this.focusNode,
    this.onChanged,
    this.onSend,
    this.onSubmit,
    this.photos,
    this.onAttachPhoto,
    this.onRemovePhoto,
    this.onClearDraft,
    this.onPhotoPickRequested,
    this.onMenuOpenChanged,
    this.onVisibleHeightChanged,
    this.replySource,
    this.onCancelReply,
  });

  final TextEditingController? controller;
  final FocusNode? focusNode;
  final ValueChanged<String>? onChanged;
  final ValueChanged<LunaOutgoingMessage>? onSend;

  /// Managed composer submission. The owner clears its draft on acceptance.
  final bool Function(LunaOutgoingMessage)? onSubmit;
  final List<LunaPickedPhoto>? photos;
  final Future<void> Function()? onAttachPhoto;
  final ValueChanged<LunaPickedPhoto>? onRemovePhoto;
  final VoidCallback? onClearDraft;
  final LunaChatMessage? replySource;
  final VoidCallback? onCancelReply;

  /// Optional custom photo picker handler (defaults to [LunaPhotoPicker.pickPhoto]).
  final Future<LunaPickedPhoto?> Function()? onPhotoPickRequested;

  /// Fired whenever the `+ -> 照片` liquid mini-capsule opens or closes.
  final ValueChanged<bool>? onMenuOpenChanged;

  /// Fired when the visible typing bar height (excluding menu headroom) changes.
  final ValueChanged<double>? onVisibleHeightChanged;

  static const Key plusButtonKey = Key('luna_plus_button');
  static const Key photoActionKey = Key('luna_photo_action');
  static const Key sendButtonKey = Key('luna_send_button');
  static const Key photoStripKey = Key('luna_attached_photo_strip');
  static const Key replyPreviewKey = Key('luna_reply_preview');
  static const Key cancelReplyKey = Key('luna_cancel_reply');

  @override
  State<LiquidGlassInputBar> createState() => LiquidGlassInputBarState();
}

class LiquidGlassInputBarState extends State<LiquidGlassInputBar>
    with
        TickerProviderStateMixin,
        WidgetsBindingObserver,
        LiquidGlassShaderState<LiquidGlassInputBar> {
  static const double _minBarHeight = 56.0;
  static const double _barRadius = 28.0;
  static const double _expandedBarRadius = 26.0;
  static const double _buttonSize = 40.0;
  static const double _buttonInset = 8.0;

  // Secondary floating mini-capsule geometry (above left side of the typing bar).
  static const double _menuWidth = 114.0;
  static const double _menuHeight = 46.0;
  static const double _menuRadius = 23.0;
  static const double _menuGap = 10.0;
  // Headroom above the main typing bar reserved for the liquid bridge + elastic overshoot.
  static const double _menuHeadroom = 68.0;

  static const double _sheenSweepRadians = 0.68;

  static const SpringDescription _menuOpenSpring = SpringDescription(
    mass: 1.0,
    stiffness: 320.0,
    damping: 21.0,
  );
  static const SpringDescription _menuCloseSpring = SpringDescription(
    mass: 1.0,
    stiffness: 430.0,
    damping: 34.0,
  );
  static const Tolerance _menuSpringTolerance = Tolerance(
    distance: 0.004,
    velocity: 0.02,
  );

  late final TextEditingController _internalController;
  late final FocusNode _internalFocusNode;
  // Keeps the EditableText state alive without losing keyboard/cursor when
  // morphing between compact single-row and 3-row photo-attached layout.
  final GlobalKey _textFieldKey = GlobalKey();
  final GlobalKey _sendButtonSlotKey = GlobalKey();
  final GlobalKey _composerBodyKey = GlobalKey();
  double _lastReportedBarHeight = _minBarHeight;

  // Event-driven optical sheen glide: wakes on interaction/focus/morph and
  // settles smoothly to 0% idle GPU/CPU burn when resting.
  late final AnimationController _sheenController;
  double _sheenBasePhase = 0.0;
  // Tactile touch sheen & lens indentation impulse.
  late final AnimationController _pressController;
  // Smooth focus rim elevation transition.
  late final AnimationController _focusController;
  // Liquid-flowing secondary mini-capsule open/close choreography.
  AnimationController? _menuController;
  Animation<double>? _menuOpacity;
  // Bespoke upward liquid-launch boost for the Sakura Pink send button.
  late final AnimationController _sendLaunchController;
  // Coupled liquid eject recoil on the typing bar when launching a message.
  AnimationController? _ejectController;
  // Decaying capillary surface ripple on tap/toggle/send impulses.
  AnimationController? _rippleController;
  // Silky upward float-out ghost text so multiline -> single-line collapse
  // glides like liquid honey instead of hard-cutting to a hollow empty box.
  AnimationController? _ghostSendController;

  final _InputRepaintNotifier _transientRepaint = _InputRepaintNotifier();
  final ValueNotifier<Offset?> _touchNotifier = ValueNotifier<Offset?>(null);

  bool _isMenuOpen = false;
  bool _isPickingPhoto = false;
  bool _isAppActive = true;
  bool _tickersEnabled = true;
  bool _ejectWasMultiline = false;
  String? _ghostSendText;
  int _menuAnimGen = 0;

  void _notifyTransient() => _transientRepaint.tick();

  int _nextPhotoId = 0;
  final List<_AttachedPhotoEntry> _attachedPhotos = <_AttachedPhotoEntry>[];

  late final Listenable _repaintListenable;

  TextEditingController get _effectiveController =>
      widget.controller ?? _internalController;

  FocusNode get _effectiveFocusNode => widget.focusNode ?? _internalFocusNode;

  void focusComposer() => _effectiveFocusNode.requestFocus();

  bool get isMenuOpen => _isMenuOpen;
  bool get _hasPhotos =>
      widget.photos?.isNotEmpty ?? _attachedPhotos.isNotEmpty;
  List<LunaPickedPhoto> get _photos =>
      widget.photos ?? [for (final entry in _attachedPhotos) entry.photo];

  double _currentSheenRadians() {
    final double swept =
        _sheenSweepRadians *
        Curves.easeOutCubic.transform(_sheenController.value);
    return (_sheenBasePhase + swept) % (math.pi * 2.0);
  }

  void _wakeSheen() {
    if (!mounted || !_tickersEnabled || !_isAppActive) return;
    _sheenBasePhase = _currentSheenRadians();
    _sheenController.forward(from: 0.0);
  }

  void _pauseTransientAnimations() {
    _sheenBasePhase = _currentSheenRadians();
    _sheenController.stop();
    if (_menuController case final controller? when controller.isAnimating) {
      _menuAnimGen++;
      controller.value = _isMenuOpen ? 1.0 : 0.0;
    }
    if (_pressController.isAnimating) {
      _pressController.value = 0.0;
    }
    if (_sendLaunchController.isAnimating) {
      _sendLaunchController.value = 0.0;
    }
    if (_ejectController case final controller? when controller.isAnimating) {
      controller.value = 0.0;
    }
    if (_rippleController case final controller? when controller.isAnimating) {
      controller.value = 0.0;
    }
    if (_ghostSendController case final controller?
        when controller.isAnimating) {
      controller.value = 0.0;
      _ghostSendText = null;
    }
  }

  void _triggerRipple() {
    if (!mounted || !_tickersEnabled || !_isAppActive) return;
    final ripple = _rippleController ??= AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 520),
    )..addListener(_notifyTransient);
    ripple.forward(from: 0.0);
  }

  void _openMenu() {
    if (_menuController == null) {
      setState(() {
        _menuController = AnimationController.unbounded(vsync: this)
          ..addListener(_notifyTransient);
        _menuOpacity = _menuController!.drive(
          const Animatable<double>.fromCallback(_photoMenuOpacity),
        );
      });
    }
    final menu = _menuController!;
    setState(() => _isMenuOpen = true);
    widget.onMenuOpenChanged?.call(true);
    if (!_tickersEnabled || !_isAppActive) {
      _menuAnimGen++;
      menu.value = 1.0;
      return;
    }
    final int gen = ++_menuAnimGen;
    final double start = menu.value.clamp(0.0, 1.06);
    menu
        .animateWith(
          SpringSimulation(
            _menuOpenSpring,
            start,
            1.0,
            1.2,
            tolerance: _menuSpringTolerance,
          ),
        )
        .whenComplete(() {
          if (mounted &&
              gen == _menuAnimGen &&
              _isMenuOpen &&
              !menu.isAnimating &&
              (menu.value - 1.0).abs() < 0.02) {
            menu.value = 1.0;
          }
        });
    _wakeSheen();
    _triggerRipple();
  }

  /// Smoothly retracts the secondary liquid mini-capsule back into the typing bar.
  void closeMenu() {
    final menu = _menuController;
    if (menu == null) return;
    if (!_isMenuOpen && menu.value <= 0.0 && !menu.isAnimating) {
      return;
    }
    if (_isMenuOpen) {
      setState(() => _isMenuOpen = false);
      widget.onMenuOpenChanged?.call(false);
    }
    if (!_tickersEnabled || !_isAppActive) {
      _menuAnimGen++;
      menu.value = 0.0;
      return;
    }
    final int gen = ++_menuAnimGen;
    final double start = menu.value.clamp(0.0, 1.06);
    if (start <= 0.001) {
      menu.value = 0.0;
      return;
    }
    menu
        .animateWith(
          SpringSimulation(
            _menuCloseSpring,
            start,
            0.0,
            -1.4,
            tolerance: _menuSpringTolerance,
          ),
        )
        .whenComplete(() {
          if (mounted &&
              gen == _menuAnimGen &&
              !_isMenuOpen &&
              !menu.isAnimating &&
              menu.value.abs() < 0.02) {
            menu.value = 0.0;
          }
        });
    _wakeSheen();
  }

  void _toggleMenu() {
    HapticFeedback.selectionClick();
    if (_isMenuOpen) {
      closeMenu();
    } else {
      _openMenu();
    }
  }

  Future<void> _handlePhotoActionTap() async {
    if (_isPickingPhoto) return;
    _isPickingPhoto = true;
    HapticFeedback.lightImpact();
    closeMenu();
    try {
      if (widget.onAttachPhoto case final attach?) {
        await attach();
        return;
      }
      final Future<LunaPickedPhoto?> Function() picker =
          widget.onPhotoPickRequested ?? LunaPhotoPicker.pickPhoto;
      final LunaPickedPhoto? picked = await picker();
      if (!mounted || picked == null) return;
      setState(() {
        _attachedPhotos.add(
          _AttachedPhotoEntry(id: _nextPhotoId++, photo: picked),
        );
      });
      _wakeSheen();
    } finally {
      _isPickingPhoto = false;
    }
  }

  void _removeAttachedPhotoById(int id) {
    final int index = _attachedPhotos.indexWhere(
      (_AttachedPhotoEntry e) => e.id == id,
    );
    if (index < 0) return;
    HapticFeedback.selectionClick();
    setState(() => _attachedPhotos.removeAt(index));
  }

  void _handleSendTap() {
    final String rawText = _effectiveController.text;
    final String text = rawText.trim();
    if (text.isEmpty && !_hasPhotos) return;
    final RenderBox? bodyBox =
        _composerBodyKey.currentContext?.findRenderObject() as RenderBox?;
    final double currentBodyHeight = (bodyBox != null && bodyBox.hasSize)
        ? bodyBox.size.height
        : _lastReportedBarHeight;
    final bool wasMultilineOrExpanded =
        currentBodyHeight > _minBarHeight + 8.0 ||
        _hasPhotos ||
        rawText.contains('\n');
    final message = LunaOutgoingMessage(
      text: text,
      photos: List.unmodifiable(_photos),
      replyToMessageId: widget.replySource?.id,
    );
    final submit = widget.onSubmit;
    if (submit != null && !submit(message)) return;

    HapticFeedback.lightImpact();
    closeMenu();
    _ejectWasMultiline = wasMultilineOrExpanded;
    if (_tickersEnabled && _isAppActive) {
      _sendLaunchController.forward(from: 0.0);
      if (_ejectController == null) {
        setState(() {
          _ejectController = AnimationController(
            vsync: this,
            duration: const Duration(milliseconds: 360),
          )..addListener(_notifyTransient);
        });
      }
      _ejectController!.forward(from: 0.0);
      if (wasMultilineOrExpanded && text.isNotEmpty) {
        setState(() => _ghostSendText = rawText);
        final ghost = _ghostSendController ??=
            AnimationController(
              vsync: this,
              duration: const Duration(milliseconds: 210),
            )..addStatusListener((status) {
              if (status == AnimationStatus.completed && mounted) {
                setState(() => _ghostSendText = null);
              }
            });
        ghost.forward(from: 0.0);
      }
    }
    if (submit == null) {
      widget.onSend?.call(message);
      _effectiveController.clear();
      widget.onChanged?.call('');
      if (_attachedPhotos.isNotEmpty) setState(() => _attachedPhotos.clear());
    }
    _wakeSheen();
    _triggerRipple();
  }

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _isAppActive =
        (WidgetsBinding.instance.lifecycleState ?? AppLifecycleState.resumed) ==
        AppLifecycleState.resumed;

    _internalController = TextEditingController();
    _internalFocusNode = FocusNode();

    _sheenController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 1400),
    );

    _pressController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 480),
    );

    _focusController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 280),
    );

    _sendLaunchController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 380),
    );

    WidgetsBinding.instance.addPostFrameCallback(
      (_) => _reportVisibleHeightIfChanged(),
    );

    _repaintListenable = Listenable.merge(<Listenable>[
      _sheenController,
      _pressController,
      _focusController,
      _sendLaunchController,
      _transientRepaint,
      _touchNotifier,
    ]);

    _effectiveFocusNode.addListener(_handleFocusChange);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final bool enabled = TickerMode.valuesOf(context).enabled;
    if (_tickersEnabled != enabled) {
      _tickersEnabled = enabled;
      if (!enabled) {
        _pauseTransientAnimations();
      }
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final bool active = state == AppLifecycleState.resumed;
    if (_isAppActive != active) {
      _isAppActive = active;
      if (!active) {
        _pauseTransientAnimations();
      }
    }
  }

  @override
  void didUpdateWidget(covariant LiquidGlassInputBar oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.focusNode != widget.focusNode) {
      final FocusNode oldNode = oldWidget.focusNode ?? _internalFocusNode;
      final FocusNode newNode = _effectiveFocusNode;
      oldNode.removeListener(_handleFocusChange);
      newNode.addListener(_handleFocusChange);
      _handleFocusChange();
    }
  }

  void _handleFocusChange() {
    if (_effectiveFocusNode.hasFocus) {
      _focusController.animateTo(1.0, curve: Curves.easeOutCubic);
      _wakeSheen();
    } else {
      _focusController.animateTo(0.0, curve: Curves.easeOutCubic);
    }
  }

  void _updateBarTouch(Offset localBarPosition, Size barSize) {
    if (barSize.width <= 0 || barSize.height <= 0) return;
    _touchNotifier.value = Offset(
      localBarPosition.dx.clamp(0.0, barSize.width),
      (localBarPosition.dy + _menuHeadroom).clamp(
        0.0,
        barSize.height + _menuHeadroom,
      ),
    );
  }

  void _onBarPointerDown(PointerDownEvent event, Size barSize) {
    _updateBarTouch(event.localPosition, barSize);
    _wakeSheen();
    _pressController.animateTo(
      1.0,
      duration: const Duration(milliseconds: 140),
      curve: Curves.easeOutCubic,
    );
  }

  void _onBarPointerMove(PointerMoveEvent event, Size barSize) {
    _updateBarTouch(event.localPosition, barSize);
  }

  void _onBarPointerEnd() {
    _pressController.animateTo(
      0.0,
      duration: const Duration(milliseconds: 520),
      curve: Curves.easeOutQuart,
    );
  }

  void _reportVisibleHeightIfChanged() {
    final ValueChanged<double>? callback = widget.onVisibleHeightChanged;
    if (callback == null || !mounted) return;
    final RenderBox? box =
        _composerBodyKey.currentContext?.findRenderObject() as RenderBox?;
    if (box == null || !box.hasSize) return;
    final double height = box.size.height;
    if ((height - _lastReportedBarHeight).abs() > 0.5) {
      _lastReportedBarHeight = height;
      callback(height);
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _effectiveFocusNode.removeListener(_handleFocusChange);
    _internalController.dispose();
    _internalFocusNode.dispose();
    _sheenController.dispose();
    _pressController.dispose();
    _focusController.dispose();
    _menuController?.dispose();
    _sendLaunchController.dispose();
    _ejectController?.dispose();
    _rippleController?.dispose();
    _ghostSendController?.dispose();
    _transientRepaint.dispose();
    _touchNotifier.dispose();
    super.dispose();
  }

  Widget _buildTextField({required EdgeInsets contentPadding}) {
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    return TextField(
      contextMenuBuilder: (context, editable) => buildLunaTextMenu(
        context,
        editable,
        onClear:
            editable.textEditingValue.text.isNotEmpty ||
                _hasPhotos ||
                widget.replySource != null
            ? widget.onClearDraft
            : null,
      ),
      key: _textFieldKey,
      controller: _effectiveController,
      focusNode: _effectiveFocusNode,
      onChanged: widget.onChanged,
      minLines: 1,
      maxLines: 4,
      keyboardType: TextInputType.multiline,
      keyboardAppearance: LunaColors.isLight(foreground)
          ? Brightness.dark
          : Brightness.light,
      textInputAction: TextInputAction.newline,
      cursorColor: Color(LunaRustBridge.appearanceConfig.value.accentColor),
      cursorWidth: 2.0,
      cursorRadius: const Radius.circular(1.2),
      style: TextStyle(
        color: foreground,
        fontSize: 16,
        height: 1.38,
        fontWeight: FontWeight.w400,
        letterSpacing: 0.15,
      ),
      decoration: InputDecoration(
        border: InputBorder.none,
        focusedBorder: InputBorder.none,
        enabledBorder: InputBorder.none,
        isCollapsed: true,
        contentPadding: contentPadding,
      ),
    );
  }

  Widget _buildPlusButton() {
    return _LiquidPlusButton(
      key: LiquidGlassInputBar.plusButtonKey,
      size: _buttonSize,
      animation: _menuController ?? kAlwaysDismissedAnimation,
      onTap: _toggleMenu,
    );
  }

  Widget _buildSendButton() {
    return ValueListenableBuilder<TextEditingValue>(
      key: _sendButtonSlotKey,
      valueListenable: _effectiveController,
      builder: (context, draft, _) {
        final canSend =
            (widget.onSubmit != null || widget.onSend != null) &&
            (draft.text.trim().isNotEmpty || _hasPhotos);
        return _SakuraSendButton(
          key: LiquidGlassInputBar.sendButtonKey,
          size: _buttonSize,
          launchAnimation: _sendLaunchController,
          onTap: canSend ? _handleSendTap : null,
        );
      },
    );
  }

  LiquidGlassGeometry _resolveGlassGeometry(
    Size canvasSize,
    double activeBarRadius,
  ) {
    final double timeRadians = _currentSheenRadians();
    final double press = _pressController.value;
    final double focus = _focusController.value;
    final double menuT = _menuController?.value ?? 0.0;
    final double sendT = _sendLaunchController.value.clamp(0.0, 1.0);
    final double launchFlare = (sendT > 0.001 && sendT < 0.999)
        ? math.sin(sendT * math.pi) * (1.0 - sendT * 0.45)
        : 0.0;
    final double rippleT = (_rippleController?.value ?? 0.0).clamp(0.0, 1.0);
    final double rippleEnv = (rippleT > 0.001 && rippleT < 0.999)
        ? math.sin(rippleT * math.pi) * math.exp(-rippleT * 2.2)
        : 0.0;

    final _LiquidMorphFrame frame = _LiquidMorphFrame.resolve(
      progress: menuT,
      canvasSize: canvasSize,
      headroom: _menuHeadroom,
      barRadius: activeBarRadius,
      menuWidth: _menuWidth,
      menuHeight: _menuHeight,
      menuRadius: _menuRadius,
      menuGap: _menuGap,
    );

    final Offset fallbackTouch = frame.barRect.center;
    final Offset rawTouch = _touchNotifier.value ?? fallbackTouch;
    final Offset effectiveTouch = (launchFlare > 0.001 && press < 0.05)
        ? Offset.lerp(
            rawTouch,
            Offset(canvasSize.width * 0.92, frame.barRect.center.dy),
            0.85,
          )!
        : rawTouch;

    return LiquidGlassGeometry(
      barRect: frame.barRect,
      barRadius: frame.barRadius,
      menuRect: frame.menuRect,
      menuRadius: frame.menuRadius,
      menuVisibility: frame.visibility,
      sminK: frame.sminK,
      touchLocal: effectiveTouch,
      timeRadians: timeRadians + rippleT * math.pi * 0.85,
      press: math.max(press, launchFlare * 0.95),
      focus: math.max(focus, launchFlare * 0.65),
      ripple: math.max(rippleEnv, launchFlare * 0.85),
      rimIntensity: 0.74 + 0.10 * focus,
      frostStrength: 0.36,
      rimAngleRad: -0.18,
    );
  }

  @override
  Widget build(BuildContext context) {
    final double dpr = MediaQuery.devicePixelRatioOf(context);
    final double activeBarRadius = _hasPhotos ? _expandedBarRadius : _barRadius;

    final eject = _ejectController ?? kAlwaysDismissedAnimation;
    final menu = _menuController ?? kAlwaysDismissedAnimation;
    final menuOpacity = _menuOpacity ?? kAlwaysDismissedAnimation;
    return AnimatedBuilder(
      animation: eject,
      builder: (BuildContext context, Widget? child) {
        final double t = eject.value;
        if (t <= 0.0005 || t >= 0.9995) return child!;
        final double u = math.pow(t, 0.55).toDouble();
        final double wave =
            (math.sin(u * math.pi) * math.cos(u * math.pi * 0.62) * 1.45).clamp(
              -0.15,
              1.0,
            );
        // When collapsing from multiline, avoid vertical scaleY stretch fighting
        // AnimatedSize's downward exhale; keep a gentle release lift & horizontal breath.
        final double liftY = (_ejectWasMultiline ? -2.6 : -4.8) * wave;
        final double sy = _ejectWasMultiline ? 1.0 : (1.0 + 0.032 * wave);
        final double sx = _ejectWasMultiline
            ? (1.0 + 0.012 * wave)
            : (1.0 - 0.006 * wave);
        final Matrix4 transform = Matrix4.diagonal3Values(sx, sy, 1.0)
          ..setTranslationRaw(0.0, liftY, 0.0);
        return Transform(
          alignment: Alignment.bottomCenter,
          transform: transform,
          child: child,
        );
      },
      child: Stack(
        alignment: Alignment.bottomCenter,
        children: <Widget>[
          // 1. Unified single-pass Impeller refractive Liquid Glass backdrop
          //    covering the main typing bar, floating `照片` droplet, and the
          //    stretching C2 `sminCubic` liquid bridge seamlessly.
          Positioned.fill(
            child: IgnorePointer(
              child: LiquidGlassBackdrop(
                shader: glassShader,
                dpr: dpr,
                geometryBuilder: (Size canvasSize) =>
                    _resolveGlassGeometry(canvasSize, activeBarRadius),
                repaint: _repaintListenable,
                child: const SizedBox.expand(),
              ),
            ),
          ),

          // 2. Main typing bar interactive content:
          //    - Compact single-row `[ + | TextField | ↑ ]` when no photo attached
          //    - Spacious 3-row `[ Photo Strip ] / [ Full-Width TextField ] / [ + ... ↑ ]`
          //      matching the reference product architecture when photos are attached.
          Padding(
            padding: const EdgeInsets.only(top: _menuHeadroom),
            child: Builder(
              builder: (BuildContext context) {
                return Listener(
                  behavior: HitTestBehavior.translucent,
                  onPointerDown: (PointerDownEvent e) {
                    final RenderBox? box =
                        context.findRenderObject() as RenderBox?;
                    if (box != null) _onBarPointerDown(e, box.size);
                  },
                  onPointerMove: (PointerMoveEvent e) {
                    final RenderBox? box =
                        context.findRenderObject() as RenderBox?;
                    if (box != null) _onBarPointerMove(e, box.size);
                  },
                  onPointerUp: (_) => _onBarPointerEnd(),
                  onPointerCancel: (_) => _onBarPointerEnd(),
                  child: NotificationListener<SizeChangedLayoutNotification>(
                    onNotification: (SizeChangedLayoutNotification _) {
                      if (widget.onVisibleHeightChanged != null) {
                        WidgetsBinding.instance.addPostFrameCallback(
                          (_) => _reportVisibleHeightIfChanged(),
                        );
                      }
                      return false;
                    },
                    child: SizeChangedLayoutNotifier(
                      child: AnimatedSize(
                        duration: const Duration(milliseconds: 420),
                        // Critically-damped liquid exhale: instant zero-delay
                        // start coupled with message launch, silky tail settle.
                        curve: const Cubic(0.18, 0.96, 0.28, 1.0),
                        alignment: Alignment.bottomCenter,
                        clipBehavior: Clip.hardEdge,
                        child: ConstrainedBox(
                          key: _composerBodyKey,
                          constraints: const BoxConstraints(
                            minHeight: _minBarHeight,
                          ),
                          child: Stack(
                            alignment: Alignment.bottomCenter,
                            children: <Widget>[
                              Column(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  _buildReplyPreview(),
                                  _hasPhotos
                                      ? _buildPhotoExpandedComposer()
                                      : _buildCompactComposer(),
                                ],
                              ),
                              if (_ghostSendText != null)
                                Positioned.fill(
                                  child: IgnorePointer(
                                    child: AnimatedBuilder(
                                      animation: _ghostSendController!,
                                      builder:
                                          (
                                            BuildContext context,
                                            Widget? child,
                                          ) {
                                            final double gt = Curves
                                                .easeOutCubic
                                                .transform(
                                                  _ghostSendController!.value
                                                      .clamp(0.0, 1.0),
                                                );
                                            final double opacity = (1.0 - gt)
                                                .clamp(0.0, 1.0);
                                            if (opacity <= 0.005) {
                                              return const SizedBox.shrink();
                                            }
                                            return FadeTransition(
                                              opacity:
                                                  AlwaysStoppedAnimation<
                                                    double
                                                  >(opacity),
                                              child: Transform.translate(
                                                offset: Offset(0.0, -16.0 * gt),
                                                child: child,
                                              ),
                                            );
                                          },
                                      child: Padding(
                                        padding: const EdgeInsets.fromLTRB(
                                          58.0,
                                          14.0,
                                          58.0,
                                          14.0,
                                        ),
                                        child: Align(
                                          alignment: Alignment.bottomLeft,
                                          child: Text(
                                            _ghostSendText!,
                                            maxLines: 4,
                                            overflow: TextOverflow.fade,
                                            style: TextStyle(
                                              color:
                                                  LunaBackdropStyle.glassForegroundOf(
                                                    context,
                                                  ),
                                              fontSize: 16,
                                              height: 1.38,
                                              fontWeight: FontWeight.w400,
                                              letterSpacing: 0.15,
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
                      ),
                    ),
                  ),
                );
              },
            ),
          ),

          // 5. Interactive secondary mini-capsule (`照片` photo upload action) on top.
          Positioned(
            left: 0.0,
            top: _menuHeadroom - _menuGap - _menuHeight,
            width: _menuWidth,
            height: _menuHeight,
            child: AnimatedBuilder(
              animation: menu,
              builder: (BuildContext context, Widget? child) {
                final double rawT = menu.value.clamp(0.0, 1.06);
                final double contentOpacity = menuOpacity.value;
                if (contentOpacity <= 0.001 && !_isMenuOpen) {
                  return const SizedBox.shrink();
                }
                final Rect menuRect = _LiquidMorphFrame.resolveMenuRect(
                  progress: rawT,
                  headroom: _menuHeadroom,
                  menuWidth: _menuWidth,
                  menuHeight: _menuHeight,
                  menuGap: _menuGap,
                );
                final double endCenterX = _menuWidth * 0.5;
                final double endCenterY =
                    _menuHeadroom - _menuGap - _menuHeight * 0.5;
                final double rideX = (menuRect.center.dx - endCenterX).clamp(
                  -36.0,
                  36.0,
                );
                final double rideY = (menuRect.center.dy - endCenterY).clamp(
                  -8.0,
                  72.0,
                );
                final double scale = 0.82 + 0.18 * contentOpacity;

                return IgnorePointer(
                  ignoring: !_isMenuOpen,
                  child: FadeTransition(
                    opacity: menuOpacity,
                    child: Transform(
                      alignment: Alignment.center,
                      transform: Matrix4.diagonal3Values(scale, scale, 1)
                        ..setTranslationRaw(rideX, rideY, 0),
                      child: child,
                    ),
                  ),
                );
              },
              child: _PhotoActionCapsuleContent(
                key: LiquidGlassInputBar.photoActionKey,
                onTap: _handlePhotoActionTap,
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildReplyPreview() {
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    final source = widget.replySource;
    final reducedMotion = MediaQuery.disableAnimationsOf(context);
    return AnimatedSwitcher(
      duration: reducedMotion
          ? Duration.zero
          : const Duration(milliseconds: 220),
      reverseDuration: reducedMotion
          ? Duration.zero
          : const Duration(milliseconds: 160),
      switchInCurve: const Cubic(0.16, 0.88, 0.24, 1),
      switchOutCurve: Curves.easeInCubic,
      layoutBuilder: (current, previous) => Stack(
        alignment: Alignment.bottomCenter,
        children: [
          for (final child in previous)
            IgnorePointer(child: ExcludeSemantics(child: child)),
          ?current,
        ],
      ),
      transitionBuilder: (child, animation) => SizeTransition(
        sizeFactor: animation,
        alignment: Alignment.bottomCenter,
        child: FadeTransition(
          opacity: animation,
          child: ScaleTransition(
            scale: Tween<double>(begin: 0.97, end: 1).animate(animation),
            alignment: Alignment.bottomCenter,
            child: child,
          ),
        ),
      ),
      child: source == null
          ? null
          : TextFieldTapRegion(
              key: LiquidGlassInputBar.replyPreviewKey,
              child: Padding(
                padding: const EdgeInsets.fromLTRB(10, 7, 10, 0),
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    color: foreground.withAlpha(0x12),
                    border: Border.all(
                      color: foreground.withAlpha(0x16),
                      width: 0.6,
                    ),
                    borderRadius: BorderRadius.circular(16),
                  ),
                  child: Padding(
                    padding: const EdgeInsets.only(left: 13),
                    child: Row(
                      children: [
                        Expanded(
                          child: LunaReplyExcerpt(
                            source: source,
                            inComposer: true,
                            color: foreground,
                          ),
                        ),
                        Semantics(
                          label: '取消引用',
                          button: true,
                          child: GestureDetector(
                            key: LiquidGlassInputBar.cancelReplyKey,
                            behavior: HitTestBehavior.opaque,
                            onTap: widget.onCancelReply,
                            child: SizedBox(
                              width: 44,
                              height: 40,
                              child: Icon(
                                Icons.close_rounded,
                                size: 16,
                                color: foreground.withAlpha(0xC0),
                              ),
                            ),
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

  /// Default single-row compact capsule when no photos are attached.
  Widget _buildCompactComposer() {
    return Row(
      crossAxisAlignment: CrossAxisAlignment.end,
      children: <Widget>[
        Padding(
          padding: const EdgeInsets.fromLTRB(
            _buttonInset,
            _buttonInset,
            4.0,
            _buttonInset,
          ),
          child: _buildPlusButton(),
        ),
        Expanded(
          child: ConstrainedBox(
            constraints: const BoxConstraints(minHeight: _minBarHeight),
            child: Center(
              heightFactor: 1.0,
              child: _buildTextField(
                contentPadding: const EdgeInsets.symmetric(
                  horizontal: 6.0,
                  vertical: 16.0,
                ),
              ),
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.fromLTRB(
            6.0,
            _buttonInset,
            _buttonInset,
            _buttonInset,
          ),
          child: _buildSendButton(),
        ),
      ],
    );
  }

  /// Spacious 3-tier expanded composer layout when one or more photos are
  /// attached: rounded photo card strip -> full-width text field -> dedicated
  /// bottom action row (`+` on left, Sakura Pink `↑` on right).
  Widget _buildLocalPhotoCard(_AttachedPhotoEntry entry) => _AttachedPhotoCard(
    key: ValueKey(entry.id),
    photo: entry.photo,
    onRemove: () => _removeAttachedPhotoById(entry.id),
  );

  Widget _buildPhotoExpandedComposer() {
    final photos = _photos;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        // Row 1: Horizontally scrollable large rounded photo preview cards.
        Padding(
          padding: const EdgeInsets.fromLTRB(12.0, 12.0, 12.0, 6.0),
          child: SingleChildScrollView(
            key: LiquidGlassInputBar.photoStripKey,
            scrollDirection: Axis.horizontal,
            physics: const BouncingScrollPhysics(),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                for (final (i, photo) in photos.indexed) ...<Widget>[
                  if (i > 0) const SizedBox(width: 10.0),
                  if (widget.photos == null)
                    _buildLocalPhotoCard(_attachedPhotos[i])
                  else
                    _AttachedPhotoCard(
                      key: ValueKey(photo.path),
                      photo: photo,
                      onRemove: () {
                        HapticFeedback.selectionClick();
                        widget.onRemovePhoto?.call(photo);
                      },
                    ),
                ],
              ],
            ),
          ),
        ),

        // Row 2: Full-width spacious multiline typing area.
        Padding(
          padding: const EdgeInsets.fromLTRB(18.0, 6.0, 18.0, 4.0),
          child: _buildTextField(
            contentPadding: const EdgeInsets.symmetric(vertical: 8.0),
          ),
        ),

        // Row 3: Dedicated bottom toolbar (`+` on far left, Sakura Pink `↑` on far right).
        Padding(
          padding: const EdgeInsets.fromLTRB(
            _buttonInset,
            2.0,
            _buttonInset,
            _buttonInset,
          ),
          child: Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: <Widget>[_buildPlusButton(), _buildSendButton()],
          ),
        ),
      ],
    );
  }
}

/// Computes synchronized geometry for both the main typing bar and the
/// liquid-flowing secondary mini-capsule across animation progress `0.0 -> 1.0`.
double _photoMenuOpacity(double progress) => Curves.easeOutCubic.transform(
  ((progress.clamp(0.0, 1.0) - 0.16) / 0.46).clamp(0.0, 1.0),
);

class _LiquidMorphFrame {
  const _LiquidMorphFrame({
    required this.barRect,
    required this.menuRect,
    required this.barRadius,
    required this.menuRadius,
    required this.visibility,
    required this.sminK,
  });

  final Rect barRect;
  final Rect menuRect;
  final double barRadius;
  final double menuRadius;
  final double visibility;
  final double sminK;

  static Rect resolveMenuRect({
    required double progress,
    required double headroom,
    required double menuWidth,
    required double menuHeight,
    required double menuGap,
  }) {
    final double rawT = progress.clamp(0.0, 1.06);
    if (rawT <= 0.0005) {
      return Rect.fromCenter(
        center: Offset(28.0, headroom + 22.0),
        width: 24.0,
        height: 24.0,
      );
    }

    final double clampedT = rawT.clamp(0.0, 1.0);
    final double sizeT = Curves.easeOutCubic.transform(
      (clampedT / 0.85).clamp(0.0, 1.0),
    );

    final double startCenterY = headroom + 22.0;
    final double endCenterY = headroom - menuGap - menuHeight * 0.5;
    final double centerY = ui.lerpDouble(startCenterY, endCenterY, rawT)!;

    final double width = ui.lerpDouble(28.0, menuWidth, sizeT)!;
    final double height = ui.lerpDouble(28.0, menuHeight, sizeT)!;

    const double leftStart = 14.0;
    final double leftX = ui.lerpDouble(leftStart, 0.0, sizeT)!;
    final double centerX = leftX + width * 0.5;

    return Rect.fromCenter(
      center: Offset(centerX, centerY),
      width: width,
      height: height,
    );
  }

  static _LiquidMorphFrame resolve({
    required double progress,
    required Size canvasSize,
    required double headroom,
    required double barRadius,
    required double menuWidth,
    required double menuHeight,
    required double menuRadius,
    required double menuGap,
  }) {
    final double barHeight = math.max(canvasSize.height - headroom, 1.0);
    final Rect barRect = Rect.fromLTWH(
      0.0,
      headroom,
      canvasSize.width,
      barHeight,
    );

    final double rawT = progress.clamp(0.0, 1.06);
    final Rect menuRect = resolveMenuRect(
      progress: rawT,
      headroom: headroom,
      menuWidth: menuWidth,
      menuHeight: menuHeight,
      menuGap: menuGap,
    );

    if (rawT <= 0.0005) {
      return _LiquidMorphFrame(
        barRect: barRect,
        menuRect: menuRect,
        barRadius: barRadius,
        menuRadius: 12.0,
        visibility: 0.0,
        sminK: 0.0,
      );
    }

    final double clampedT = rawT.clamp(0.0, 1.0);
    final double sizeT = Curves.easeOutCubic.transform(
      (clampedT / 0.85).clamp(0.0, 1.0),
    );
    final double radius = math.min(
      ui.lerpDouble(14.0, menuRadius, sizeT)!,
      math.min(menuRect.width, menuRect.height) * 0.5,
    );

    double sminK = 0.0;
    if (clampedT < 0.70) {
      final double u = clampedT / 0.70;
      sminK = 28.0 * math.sin(u * math.pi);
    }

    return _LiquidMorphFrame(
      barRect: barRect,
      menuRect: menuRect,
      barRadius: barRadius,
      menuRadius: radius,
      visibility: (clampedT / 0.12).clamp(0.0, 1.0),
      sminK: sminK,
    );
  }
}

/// Left plump, rounded, cute & minimalist white `+` button that smoothly rotates
/// 45° as the secondary liquid mini-capsule flows open.
class _LiquidPlusButton extends StatelessWidget {
  const _LiquidPlusButton({
    super.key,
    required this.size,
    required this.animation,
    required this.onTap,
  });

  final double size;
  final Animation<double> animation;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    return Semantics(
      button: true,
      label: '打开更多功能',
      child: Material(
        color: Colors.transparent,
        child: InkWell(
          onTap: onTap,
          customBorder: const CircleBorder(),
          splashColor: foreground.withAlpha(0x1F),
          highlightColor: foreground.withAlpha(0x14),
          child: SizedBox(
            width: size,
            height: size,
            child: Center(
              child: AnimatedBuilder(
                animation: animation,
                builder: (BuildContext context, Widget? child) {
                  final double angle =
                      animation.value.clamp(0.0, 1.06) * (math.pi / 4.0);
                  return Transform.rotate(angle: angle, child: child);
                },
                child: LunaGlyph.plus(size: 18.0, color: foreground),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Right circular send button with a theme-aware arrow and liquid launch.
class _SakuraSendButton extends StatefulWidget {
  const _SakuraSendButton({
    super.key,
    required this.size,
    required this.launchAnimation,
    required this.onTap,
  });

  final double size;
  final Animation<double> launchAnimation;
  final VoidCallback? onTap;

  @override
  State<_SakuraSendButton> createState() => _SakuraSendButtonState();
}

class _SakuraSendButtonState extends State<_SakuraSendButton> {
  bool _isPressed = false;

  void _setPressed(bool pressed) {
    if (_isPressed != pressed) {
      setState(() => _isPressed = pressed);
    }
  }

  @override
  Widget build(BuildContext context) {
    final enabled = widget.onTap != null;
    final reduceMotion = MediaQuery.disableAnimationsOf(context);
    final light = LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light;
    const lightInk = LunaColors.ivoryForeground;
    final idleFill = light
        ? Color.alphaBlend(
            lightInk.withValues(alpha: .08),
            Color.lerp(
              LunaBackdropStyle.solidColorOf(context),
              LunaColors.pureWhite,
              .5,
            )!,
          )
        : const Color(0x1AFFFFFF);
    final borderColor = light
        ? lightInk.withValues(alpha: .15)
        : const Color(0x26FFFFFF);
    return Semantics(
      button: true,
      enabled: enabled,
      label: '发送消息',
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTapDown: enabled ? (_) => _setPressed(true) : null,
        onTapUp: enabled ? (_) => _setPressed(false) : null,
        onTapCancel: enabled ? () => _setPressed(false) : null,
        onTap: widget.onTap,
        child: AnimatedScale(
          scale: enabled && _isPressed ? 0.90 : 1.0,
          duration: const Duration(milliseconds: 140),
          curve: Curves.easeOutCubic,
          child: ValueListenableBuilder<AppearanceConfigDto>(
            valueListenable: LunaRustBridge.appearanceConfig,
            builder: (context, cfg, _) {
              final accent = Color(cfg.accentColor);
              final activeGlyph = accent.computeLuminance() > 0.72
                  ? LunaColors.pureBlack
                  : LunaColors.pureWhite;
              return TweenAnimationBuilder<double>(
                tween: Tween<double>(end: enabled ? 1.0 : 0.0),
                duration: reduceMotion
                    ? Duration.zero
                    : Duration(milliseconds: enabled ? 150 : 140),
                curve: Curves.easeOutCubic,
                builder: (context, tint, _) {
                  final fill = Color.alphaBlend(
                    accent.withValues(alpha: accent.a * tint),
                    idleFill,
                  );
                  final Color glyph;
                  if (light) {
                    glyph = LunaColors.isLight(fill)
                        ? Color.lerp(
                            lightInk.withValues(alpha: .72),
                            LunaColors.pureBlack,
                            tint,
                          )!
                        : LunaColors.pureWhite;
                  } else {
                    glyph = Color.lerp(
                      const Color(0x70FFFFFF),
                      activeGlyph,
                      tint,
                    )!;
                  }
                  return AnimatedBuilder(
                    animation: widget.launchAnimation,
                    child: LunaGlyph.upArrow(size: 18.0, color: glyph),
                    builder: (context, arrow) {
                      final double t = widget.launchAnimation.value;
                      final double pulse =
                          math.sin(t * math.pi * 2.0) * math.exp(-t * 3.8);
                      final double sx = 1.0 - 0.075 * pulse;
                      final double sy = 1.0 + 0.085 * pulse;

                      double arrowY = 0.0;
                      double arrowOpacity = 1.0;
                      if (t > 0.001 && t < 0.999) {
                        if (t < 0.42) {
                          final double u = Curves.easeInCubic.transform(
                            t / 0.42,
                          );
                          arrowY = -14.0 * u;
                          arrowOpacity = (1.0 - u * 1.15).clamp(0.0, 1.0);
                        } else {
                          final double u = Curves.easeOutBack.transform(
                            ((t - 0.42) / 0.58).clamp(0.0, 1.0),
                          );
                          arrowY = 12.0 * (1.0 - u);
                          arrowOpacity = ((t - 0.42) / 0.25).clamp(0.0, 1.0);
                        }
                      }

                      return Transform(
                        alignment: Alignment.center,
                        transform: Matrix4.diagonal3Values(sx, sy, 1.0),
                        child: ClipOval(
                          child: Container(
                            width: widget.size,
                            height: widget.size,
                            decoration: BoxDecoration(
                              color: fill,
                              shape: BoxShape.circle,
                              border: Border.all(
                                color: borderColor,
                                width: 0.6,
                              ),
                            ),
                            child: Center(
                              child: FadeTransition(
                                opacity: AlwaysStoppedAnimation<double>(
                                  arrowOpacity,
                                ),
                                child: Transform.translate(
                                  offset: Offset(0.0, arrowY),
                                  child: arrow,
                                ),
                              ),
                            ),
                          ),
                        ),
                      );
                    },
                  );
                },
              );
            },
          ),
        ),
      ),
    );
  }
}

/// Interactive content inside the floating secondary liquid-glass mini-capsule:
/// plump rounded photo icon + `照片` label.
class _PhotoActionCapsuleContent extends StatelessWidget {
  const _PhotoActionCapsuleContent({super.key, required this.onTap});

  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    return Semantics(
      button: true,
      label: '照片',
      child: Material(
        color: Colors.transparent,
        child: InkWell(
          onTap: onTap,
          borderRadius: BorderRadius.circular(23.0),
          splashColor: foreground.withAlpha(0x22),
          highlightColor: foreground.withAlpha(0x16),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 18.0),
            child: Row(
              mainAxisAlignment: MainAxisAlignment.center,
              mainAxisSize: MainAxisSize.max,
              children: <Widget>[
                LunaGlyph.photo(size: 19.0, color: foreground),
                const SizedBox(width: 9.0),
                Text(
                  '照片',
                  style: TextStyle(
                    color: foreground,
                    fontSize: 15.0,
                    fontWeight: FontWeight.w500,
                    height: 1.1,
                    letterSpacing: 0.3,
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

/// Spacious rounded photo preview card shown in the top row of the expanded
/// composer, featuring an inner circular smoked-glass `×` dismiss button in
/// the top-right corner and a gentle liquid pop-in reveal.
///
/// Performs zero synchronous filesystem I/O during `build()`.
class _AttachedPhotoCard extends StatelessWidget {
  const _AttachedPhotoCard({
    super.key,
    required this.photo,
    required this.onRemove,
  });

  final LunaPickedPhoto photo;
  final VoidCallback onRemove;

  static Widget _fallbackGlyph() =>
      const Center(child: LunaGlyph.photo(size: 26.0));

  @override
  Widget build(BuildContext context) {
    return TweenAnimationBuilder<double>(
      tween: Tween<double>(begin: 0.0, end: 1.0),
      duration: const Duration(milliseconds: 280),
      curve: Curves.easeOutBack,
      builder: (BuildContext context, double value, Widget? child) {
        final double clampedOpacity = value.clamp(0.0, 1.0);
        return FadeTransition(
          opacity: AlwaysStoppedAnimation<double>(clampedOpacity),
          child: Transform.scale(
            scale: 0.84 + 0.16 * value,
            alignment: Alignment.bottomLeft,
            child: child,
          ),
        );
      },
      child: Container(
        width: 82.0,
        height: 82.0,
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(16.0),
          color: const Color(0xFF141416),
          border: Border.all(color: const Color(0x22FFFFFF), width: 0.7),
        ),
        child: ClipRRect(
          borderRadius: BorderRadius.circular(15.3),
          child: Stack(
            fit: StackFit.expand,
            children: <Widget>[
              if (photo.path.isNotEmpty)
                Image.file(
                  File(photo.path),
                  fit: BoxFit.cover,
                  cacheWidth: 256,
                  gaplessPlayback: true,
                  errorBuilder: (
                    BuildContext context,
                    Object error,
                    StackTrace? stackTrace,
                  ) => _fallbackGlyph(),
                )
              else
                _fallbackGlyph(),

              // Subtle circular dark translucent `×` dismiss button tucked
              // cleanly inside the top-right corner of the photo card.
              Positioned(
                top: 6.0,
                right: 6.0,
                child: Semantics(
                  button: true,
                  label: '移除照片',
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onTap: onRemove,
                    child: Container(
                      width: 24.0,
                      height: 24.0,
                      decoration: BoxDecoration(
                        color: const Color(0xB82E2E32),
                        shape: BoxShape.circle,
                        border: Border.all(
                          color: const Color(0x28FFFFFF),
                          width: 0.5,
                        ),
                      ),
                      child: Center(
                        child: Transform.rotate(
                          angle: math.pi / 4.0,
                          child: const LunaGlyph.plus(size: 11.5),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
