import 'dart:async';

import 'package:luna/widgets/luna_cute_controls.dart' show showLunaToast;
import 'package:luna/widgets/luna_voice_widgets.dart';
import 'package:luna/services/luna_voice.dart';

import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/widgets/luna_reply_excerpt.dart';
import 'package:luna/widgets/luna_text_menu.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_surface.dart';

export 'package:luna/models/luna_chat_models.dart' show LunaOutgoingMessage;

class _InputRepaintNotifier extends ChangeNotifier {
  void tick() => notifyListeners();
}

/// A four-slot composer whose surrounding screen owns the keyboard and drawers.
class LiquidGlassInputBar extends StatefulWidget {
  const LiquidGlassInputBar({
    super.key,
    this.controller,
    this.focusNode,
    this.onChanged,
    this.onSend,
    this.onSubmit,
    this.onVoice,
    this.closeComposer,
    this.photos = const [],
    this.onMore,
    this.onStickers,
    this.onComposerTap,
    this.moreOpen = false,
    this.stickersOpen = false,
    this.onRemovePhoto,
    this.onClearDraft,
    this.onVisibleHeightChanged,
    this.replySource,
    this.onCancelReply,
    this.inputFormatters,
  });

  final TextEditingController? controller;
  final FocusNode? focusNode;
  final ValueChanged<String>? onChanged;
  final ValueChanged<LunaOutgoingMessage>? onSend;

  /// Managed composer submission. The owner clears its draft on acceptance.
  final FutureOr<bool> Function(LunaOutgoingMessage)? onSubmit;
  final List<TextInputFormatter>? inputFormatters;
  final List<LunaPickedPhoto> photos;
  final VoidCallback? onMore;
  final VoidCallback? onStickers;
  final VoidCallback? onComposerTap;
  final VoiceSubmit? onVoice;
  final VoidCallback? closeComposer;
  final bool moreOpen;
  final bool stickersOpen;
  final ValueChanged<LunaPickedPhoto>? onRemovePhoto;
  final VoidCallback? onClearDraft;
  final LunaChatMessage? replySource;
  final VoidCallback? onCancelReply;

  /// Reports the animated height of the composer, including its previews.
  final ValueChanged<double>? onVisibleHeightChanged;

  static const Key plusButtonKey = Key('luna_plus_button');
  static const Key photoActionKey = Key('luna_photo_action');
  static const Key stickerButtonKey = Key('luna_sticker_button');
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
  static const double _buttonSize = LunaSendButtonFace.size;
  static const double _buttonInset = 8.0;

  static const double _sheenSweepRadians = 0.68;

  late final TextEditingController _internalController;
  late final FocusNode _internalFocusNode;
  final GlobalKey _textFieldKey = GlobalKey();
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
  // Upward launch coupled to the composer glass.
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

  bool _isAppActive = true;
  bool _tickersEnabled = true;
  bool _ejectWasMultiline = false;
  bool _submitting = false;
  bool _voice = false;
  String? _ghostSendText;

  void _notifyTransient() => _transientRepaint.tick();

  late final Listenable _repaintListenable;

  TextEditingController get _effectiveController =>
      widget.controller ?? _internalController;

  FocusNode get _effectiveFocusNode => widget.focusNode ?? _internalFocusNode;

  bool get _hasPhotos => widget.photos.isNotEmpty;

  double _currentSheenRadians() {
    final double swept =
        _sheenSweepRadians *
        Curves.easeOutCubic.transform(_sheenController.value);
    return (_sheenBasePhase + swept) % (math.pi * 2.0);
  }

  bool get _isLiquidGlass =>
      mounted &&
      LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.liquidGlass;

  void _wakeSheen() {
    if (!mounted || !_isLiquidGlass || !_tickersEnabled || !_isAppActive) {
      return;
    }
    _sheenBasePhase = _currentSheenRadians();
    _sheenController.forward(from: 0.0);
  }

  void _pauseTransientAnimations() {
    _sheenBasePhase = _currentSheenRadians();
    _sheenController.stop();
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
    if (_ghostSendText != null) {
      _ghostSendController!.value = 0.0;
      _ghostSendText = null;
    }
  }

  void _triggerRipple() {
    if (!mounted || !_isLiquidGlass || !_tickersEnabled || !_isAppActive) {
      return;
    }
    final ripple = _rippleController ??= AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 520),
    )..addListener(_notifyTransient);
    ripple.forward(from: 0.0);
  }

  Future<void> _handleSendTap() async {
    if (_submitting) return;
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
      photos: List.unmodifiable(widget.photos),
      replyToMessageId: widget.replySource?.id,
    );
    final submit = widget.onSubmit;
    final accepted = submit?.call(message);
    if (accepted is Future<bool>) {
      _submitting = true;
      try {
        if (!await accepted || !mounted) return;
      } finally {
        _submitting = false;
      }
    } else if (accepted == false) {
      return;
    }

    HapticFeedback.lightImpact();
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
      if (_voice) setState(() => _voice = false);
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
      localBarPosition.dy.clamp(0.0, barSize.height),
    );
  }

  void _onBarPointerDown(PointerDownEvent event, Size barSize) {
    if (!_isLiquidGlass) return;
    _updateBarTouch(event.localPosition, barSize);
    _wakeSheen();
    _pressController.animateTo(
      1.0,
      duration: const Duration(milliseconds: 140),
      curve: Curves.easeOutCubic,
    );
  }

  void _onBarPointerMove(PointerMoveEvent event, Size barSize) {
    if (!_isLiquidGlass) return;
    _updateBarTouch(event.localPosition, barSize);
  }

  void _onBarPointerEnd() {
    if (!_isLiquidGlass) return;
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
      inputFormatters: widget.inputFormatters,
      onChanged: widget.onChanged,
      onTap: widget.onComposerTap,
      minLines: 1,
      maxLines: 4,
      keyboardType: TextInputType.multiline,
      keyboardAppearance: LunaColors.isLight(foreground)
          ? Brightness.dark
          : Brightness.light,
      textInputAction: TextInputAction.newline,
      cursorColor: LunaThemeScope.of(context).accentColor,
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

  Widget _buildStickerButton(Color foreground) {
    final duration = MediaQuery.disableAnimationsOf(context)
        ? Duration.zero
        : const Duration(milliseconds: 195);
    final selected = widget.stickersOpen;
    return _ComposerButton(
      key: LiquidGlassInputBar.stickerButtonKey,
      label: selected ? '键盘' : '表情包',
      onTap: widget.onStickers,
      child: AnimatedSwitcher(
        duration: duration,
        switchInCurve: Curves.easeOutCubic,
        switchOutCurve: Curves.easeOutCubic,
        transitionBuilder: _iconTransition,
        child: selected
            ? LunaGlyph.keyboard(
                key: const ValueKey('keyboard'),
                color: foreground,
              )
            : LunaGlyph.sticker(
                key: const ValueKey('stickers'),
                color: foreground,
              ),
      ),
    );
  }

  Widget _buildTrailingButton(Color accent, Color foreground) {
    final duration = MediaQuery.disableAnimationsOf(context)
        ? Duration.zero
        : const Duration(milliseconds: 190);
    return ValueListenableBuilder<TextEditingValue>(
      valueListenable: _effectiveController,
      builder: (context, draft, _) {
        final hasDraft =
            !_voice && (draft.text.trim().isNotEmpty || _hasPhotos);
        final canSend = widget.onSubmit != null || widget.onSend != null;
        return TweenAnimationBuilder<double>(
          tween: Tween(begin: hasDraft ? 1 : 0, end: hasDraft ? 1 : 0),
          duration: duration,
          curve: Curves.easeOutCubic,
          builder: (context, progress, _) => _ComposerButton(
            key: hasDraft
                ? LiquidGlassInputBar.sendButtonKey
                : LiquidGlassInputBar.plusButtonKey,
            label: hasDraft ? '发送消息' : (widget.moreOpen ? '收起更多功能' : '更多功能'),
            onTap: hasDraft ? (canSend ? _handleSendTap : null) : widget.onMore,
            onLongPress: hasDraft ? widget.onMore : null,
            child: Stack(
              alignment: Alignment.center,
              children: [
                if (progress < 1)
                  Opacity(
                    opacity: 1 - progress,
                    child: AnimatedContainer(
                      duration: duration,
                      curve: Curves.easeOutCubic,
                      width: _buttonSize,
                      height: _buttonSize,
                      decoration: BoxDecoration(
                        shape: BoxShape.circle,
                        color: widget.moreOpen
                            ? accent
                            : foreground.withValues(alpha: 0),
                        border: Border.all(
                          color: foreground.withValues(
                            alpha: widget.moreOpen ? .21 : 0,
                          ),
                          width: .6,
                        ),
                      ),
                      child: Center(
                        child: AnimatedRotation(
                          turns: widget.moreOpen ? .125 : 0,
                          duration: duration,
                          curve: Curves.easeOutCubic,
                          child: Transform.scale(
                            scale: 1 - .15 * progress,
                            child: LunaGlyph.plus(
                              size: 21.5,
                              fill: 0.25,
                              color: widget.moreOpen
                                  ? LunaColors.onFill(accent)
                                  : foreground,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                if (progress > 0)
                  Opacity(
                    opacity: progress * (canSend ? 1.0 : .45),
                    child: Transform.scale(
                      scale: .86 + .14 * progress,
                      child: LunaSendButtonFace(
                        accent: accent,
                        launchAnimation: _sendLaunchController,
                      ),
                    ),
                  ),
              ],
            ),
          ),
        );
      },
    );
  }

  static Widget _iconTransition(Widget child, Animation<double> animation) =>
      FadeTransition(
        opacity: animation,
        child: ScaleTransition(
          scale: Tween<double>(begin: .84, end: 1).animate(animation),
          child: child,
        ),
      );

  LiquidGlassGeometry _resolveGlassGeometry(
    Size canvasSize,
    double activeBarRadius,
  ) {
    final double timeRadians = _currentSheenRadians();
    final double press = _pressController.value;
    final double focus = _focusController.value;
    final double sendT = _sendLaunchController.value.clamp(0.0, 1.0);
    final double launchFlare = (sendT > 0.001 && sendT < 0.999)
        ? math.sin(sendT * math.pi) * (1.0 - sendT * 0.45)
        : 0.0;
    final double rippleT = (_rippleController?.value ?? 0.0).clamp(0.0, 1.0);
    final double rippleEnv = (rippleT > 0.001 && rippleT < 0.999)
        ? math.sin(rippleT * math.pi) * math.exp(-rippleT * 2.2)
        : 0.0;

    final barRect = Offset.zero & canvasSize;
    final Offset fallbackTouch = barRect.center;
    final Offset rawTouch = _touchNotifier.value ?? fallbackTouch;
    final Offset effectiveTouch = (launchFlare > 0.001 && press < 0.05)
        ? Offset.lerp(
            rawTouch,
            Offset(canvasSize.width * 0.92, barRect.center.dy),
            0.85,
          )!
        : rawTouch;

    return LiquidGlassGeometry(
      barRect: barRect,
      barRadius: activeBarRadius,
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
    final bool isLiquid =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.liquidGlass;

    final eject = _ejectController ?? kAlwaysDismissedAnimation;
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
          // Dual-material composer backdrop: zero-shader Material You superellipse
          // tonal capsule in standard mode; refractive Liquid Glass in opt-in mode.
          Positioned.fill(
            child: IgnorePointer(
              child: isLiquid
                  ? LiquidGlassBackdrop(
                      shader: glassShader,
                      dpr: dpr,
                      geometryBuilder: (Size canvasSize) =>
                          _resolveGlassGeometry(canvasSize, activeBarRadius),
                      repaint: _repaintListenable,
                      child: const SizedBox.expand(),
                    )
                  : AnimatedBuilder(
                      animation: _focusController,
                      builder: (BuildContext context, _) {
                        final prism.ColorScheme scheme = prism.Theme.of(context)
                            .colorScheme;
                        final BorderSide restSide =
                            LunaSurface.floatingBorderSideOf(
                              context,
                              alwaysOnPureBlack: true,
                            );
                        final double focusT = Curves.easeOutCubic.transform(
                          _focusController.value.clamp(0.0, 1.0),
                        );
                        final BorderSide activeSide = BorderSide(
                          color: scheme.primary.withValues(
                            alpha: scheme.brightness == Brightness.dark
                                ? 0.42
                                : 0.34,
                          ),
                          width: 1.0,
                        );
                        final BorderSide side = focusT <= 0.005
                            ? restSide
                            : BorderSide.lerp(restSide, activeSide, focusT);
                        return DecoratedBox(
                          decoration: ShapeDecoration(
                            color: LunaSurface.floatingFillOf(context),
                            shape: prism.AppShape.all(activeBarRadius)
                                .copyWith(side: side),
                            shadows: LunaSurface.floatingShadowsOf(
                              context,
                              prominent: true,
                            ),
                          ),
                        );
                      },
                    ),
            ),
          ),

          Builder(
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
                      key: _composerBodyKey,
                      duration: MediaQuery.disableAnimationsOf(context)
                          ? Duration.zero
                          : const Duration(milliseconds: 300),
                      // Critically-damped liquid exhale: instant zero-delay
                      // start coupled with message launch, silky tail settle.
                      curve: const Cubic(0.18, 0.96, 0.28, 1.0),
                      alignment: Alignment.bottomCenter,
                      clipBehavior: Clip.hardEdge,
                      child: ConstrainedBox(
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
                                if (!_voice && _hasPhotos) _buildPhotoStrip(),
                                _buildComposerRow(),
                              ],
                            ),
                            if (_ghostSendText != null)
                              Positioned.fill(
                                child: IgnorePointer(
                                  child: AnimatedBuilder(
                                    animation: _ghostSendController!,
                                    builder:
                                        (BuildContext context, Widget? child) {
                                          final double gt = Curves.easeOutCubic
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
                                                AlwaysStoppedAnimation<double>(
                                                  opacity,
                                                ),
                                            child: Transform.translate(
                                              offset: Offset(0.0, -16.0 * gt),
                                              child: child,
                                            ),
                                          );
                                        },
                                    child: Padding(
                                      padding: const EdgeInsets.fromLTRB(
                                        54.0,
                                        14.0,
                                        96.0,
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
        ],
      ),
    );
  }

  Widget _buildReplyPreview() {
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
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
                  decoration: isStandard
                      ? ShapeDecoration(
                          color: scheme.surfaceContainerHigh,
                          shape: prism.AppShape.all(16).copyWith(
                            side: BorderSide(
                              color: scheme.outlineVariant.withValues(
                                alpha: 0.36,
                              ),
                              width: 0.65,
                            ),
                          ),
                        )
                      : BoxDecoration(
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
                        if (isStandard) ...[
                          Container(
                            width: 2.5,
                            height: 18,
                            decoration: BoxDecoration(
                              color: LunaThemeScope.of(context).accentColor,
                              borderRadius: BorderRadius.circular(2),
                            ),
                          ),
                          const SizedBox(width: 9),
                        ],
                        Expanded(
                          child: LunaReplyExcerpt(
                            source: source,
                            inComposer: true,
                            color: isStandard
                                ? scheme.onSurfaceVariant
                                : foreground,
                          ),
                        ),
                        Semantics(
                          label: '取消引用',
                          button: true,
                          child: isStandard
                              ? prism.PressSurface(
                                  key: LiquidGlassInputBar.cancelReplyKey,
                                  fill: const Color(0x00000000),
                                  shape: prism.AppShape.full,
                                  onPressed: widget.onCancelReply,
                                  child: SizedBox(
                                    width: 44,
                                    height: 40,
                                    child: Center(
                                      child: LunaGlyph.close(
                                        size: 16,
                                        color: scheme.onSurfaceVariant,
                                      ),
                                    ),
                                  ),
                                )
                              : GestureDetector(
                                  key: LiquidGlassInputBar.cancelReplyKey,
                                  behavior: HitTestBehavior.opaque,
                                  onTap: widget.onCancelReply,
                                  child: SizedBox(
                                    width: 44,
                                    height: 40,
                                    child: LunaGlyph.close(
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

  Widget _buildComposerRow() {
    final duration = MediaQuery.disableAnimationsOf(context)
        ? Duration.zero
        : const Duration(milliseconds: 190);
    Widget fade(bool active, Widget child) => IgnorePointer(
      ignoring: !active,
      child: AnimatedOpacity(
        duration: duration,
        opacity: active ? 1 : 0,
        curve: active ? Curves.easeOutCubic : Curves.easeInCubic,
        child: child,
      ),
    );
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (context, appearance, textField) {
        final accent = LunaThemeScope.of(context).accentColor;
        return Row(
          crossAxisAlignment: CrossAxisAlignment.end,
          children: <Widget>[
            Padding(
              padding: const EdgeInsets.fromLTRB(
                _buttonInset,
                _buttonInset,
                2,
                _buttonInset,
              ),
              child: _ComposerButton(
                label: _voice ? '键盘输入' : '语音输入',
                onTap: () {
                  if (!_voice &&
                      LunaVoice.config.value?.provider.canHear == false) {
                    showLunaToast(context, '当前语音服务仅支持合成');
                    return;
                  }
                  if (!_voice && LunaVoice.config.value == null) {
                    showLunaToast(context, '请先在模型中配置语音模型');
                    return;
                  }
                  HapticFeedback.selectionClick();
                  setState(() => _voice = !_voice);
                  if (_voice) {
                    _effectiveFocusNode.unfocus();
                    widget.closeComposer?.call();
                  } else {
                    WidgetsBinding.instance.addPostFrameCallback((_) {
                      if (mounted && !_voice) {
                        _effectiveFocusNode.requestFocus();
                      }
                    });
                  }
                },
                child: AnimatedSwitcher(
                  duration: duration,
                  child: _voice
                      ? LunaGlyph.keyboard(
                          key: const ValueKey('keyboard'),
                          color: foreground,
                        )
                      : LunaGlyph.voiceWave(
                          key: const ValueKey('wave'),
                          color: foreground,
                        ),
                ),
              ),
            ),
            Expanded(
              // The outer composer owns the height animation. Keep one mounted
              // editor so rapid reversals preserve focus, selection and draft.
              child: Stack(
                alignment: Alignment.center,
                children: [
                  Positioned(
                    left: _voice ? 0 : null,
                    right: _voice ? 0 : null,
                    bottom: _voice ? 0 : null,
                    child: fade(!_voice, textField!),
                  ),
                  fade(
                    _voice,
                    SizedBox(
                      height: _minBarHeight,
                      width: double.infinity,
                      child: VoiceHold(
                        submit: _voice ? widget.onVoice : null,
                        ink: foreground,
                      ),
                    ),
                  ),
                ],
              ),
            ),
            Padding(
              padding: const EdgeInsets.symmetric(vertical: _buttonInset),
              child: _buildStickerButton(foreground),
            ),
            Padding(
              padding: const EdgeInsets.fromLTRB(
                2,
                _buttonInset,
                _buttonInset,
                _buttonInset,
              ),
              child: _buildTrailingButton(accent, foreground),
            ),
          ],
        );
      },
      child: ConstrainedBox(
        constraints: const BoxConstraints(minHeight: _minBarHeight),
        child: Center(
          heightFactor: 1,
          child: _buildTextField(
            contentPadding: const EdgeInsets.symmetric(
              horizontal: 6,
              vertical: 16,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildPhotoStrip() => Padding(
    padding: const EdgeInsets.fromLTRB(12, 12, 12, 0),
    child: Align(
      alignment: Alignment.centerLeft,
      child: SingleChildScrollView(
        key: LiquidGlassInputBar.photoStripKey,
        scrollDirection: Axis.horizontal,
        physics: const BouncingScrollPhysics(),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          spacing: 10,
          children: [
            for (final photo in widget.photos)
              _AttachedPhotoCard(
                key: ValueKey(photo.path),
                photo: photo,
                onRemove: () {
                  HapticFeedback.selectionClick();
                  widget.onRemovePhoto?.call(photo);
                },
              ),
          ],
        ),
      ),
    ),
  );
}

class _ComposerButton extends StatelessWidget {
  const _ComposerButton({
    super.key,
    required this.label,
    required this.onTap,
    this.onLongPress,
    required this.child,
  });

  final String label;
  final VoidCallback? onTap;
  final VoidCallback? onLongPress;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final Widget body = SizedBox.square(
      dimension: LunaSendButtonFace.size,
      child: Center(child: child),
    );
    if (isStandard) {
      final Widget press = prism.PressSurface(
        fill: const Color(0x00000000),
        shape: prism.AppShape.full,
        onPressed: onTap,
        inert: onTap == null && onLongPress == null,
        child: body,
      );
      return Semantics(
        button: true,
        enabled: onTap != null,
        label: label,
        hint: onLongPress == null ? null : '长按打开更多功能',
        child: onLongPress == null
            ? press
            : GestureDetector(
                behavior: HitTestBehavior.translucent,
                onLongPress: onLongPress,
                child: press,
              ),
      );
    }
    return Semantics(
      button: true,
      enabled: onTap != null,
      label: label,
      hint: onLongPress == null ? null : '长按打开更多功能',
      child: LunaElasticPress(
        enabled: onTap != null,
        pressedScale: .92,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: onTap,
          onLongPress: onLongPress,
          child: body,
        ),
      ),
    );
  }
}

/// Shared send-button visuals for the composer and the appearance preview.
class LunaSendButtonFace extends StatelessWidget {
  const LunaSendButtonFace({
    super.key,
    required this.accent,
    this.launchAnimation = kAlwaysDismissedAnimation,
  });

  static const double size = 40.0;

  final Color accent;
  final Animation<double> launchAnimation;

  @override
  Widget build(BuildContext context) {
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    final LunaResolvedTheme? resolved = LunaThemeScope.maybeOf(context);
    final bool isStandard =
        resolved == null || resolved.surfaceStyle == LunaSurfaceStyle.standard;
    final surface =
        LunaBackdropStyle.solidColorOf(context) ??
        Theme.of(context).colorScheme.surface;
    final fill = Color.alphaBlend(accent, surface);
    final Color? borderColor = isStandard
        ? null
        : foreground.withValues(alpha: .24);
    final prism.ColorScheme? prismScheme = resolved != null
        ? prism.Theme.of(context).colorScheme
        : null;
    final Color glyph =
        prismScheme != null && fill.toARGB32() == prismScheme.primary.toARGB32()
        ? prismScheme.onPrimary
        : LunaColors.onFill(fill);

    return AnimatedBuilder(
      animation: launchAnimation,
      child: LunaGlyph.upArrow(size: 21.0, fill: 0.65, color: glyph),
      builder: (context, arrow) {
        final double t = launchAnimation.value;
        final double pulse = math.sin(t * math.pi * 2.0) * math.exp(-t * 3.8);
        final double sx = 1.0 - 0.075 * pulse;
        final double sy = 1.0 + 0.085 * pulse;

        double arrowY = 0.0;
        double arrowOpacity = 1.0;
        if (t > 0.001 && t < 0.999) {
          if (t < 0.42) {
            final double u = Curves.easeInCubic.transform(t / 0.42);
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
              width: size,
              height: size,
              decoration: BoxDecoration(
                color: fill,
                shape: BoxShape.circle,
                border: borderColor == null
                    ? null
                    : Border.all(color: borderColor, width: 0.6),
              ),
              child: Center(
                child: FadeTransition(
                  opacity: AlwaysStoppedAnimation<double>(arrowOpacity),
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
  }
}

class _AttachedPhotoCard extends StatelessWidget {
  const _AttachedPhotoCard({
    super.key,
    required this.photo,
    required this.onRemove,
  });

  final LunaPickedPhoto photo;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) {
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme? prismScheme = isStandard
        ? prism.Theme.of(context).colorScheme
        : null;
    final surface =
        prismScheme?.surfaceContainerHighest ??
        LunaBackdropStyle.solidColorOf(context) ??
        Theme.of(context).colorScheme.surface;
    final Color dismissFill =
        prismScheme?.inverseSurface.withValues(alpha: 0.88) ?? surface;
    final Color dismissInk =
        prismScheme?.onInverseSurface ?? LunaColors.onFill(surface);
    final fallback = Center(
      child: LunaGlyph.photo(size: 26.0, color: foreground),
    );
    return TweenAnimationBuilder<double>(
      tween: Tween<double>(begin: 0.0, end: 1.0),
      duration: MediaQuery.disableAnimationsOf(context)
          ? Duration.zero
          : const Duration(milliseconds: 230),
      curve: Curves.easeOutCubic,
      builder: (BuildContext context, double value, Widget? child) {
        final double clampedOpacity = value.clamp(0.0, 1.0);
        return FadeTransition(
          opacity: AlwaysStoppedAnimation<double>(clampedOpacity),
          child: Transform.scale(
            scale: .94 + .06 * value,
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
          color: surface,
          border: Border.all(
            color: foreground.withValues(alpha: .18),
            width: 0.7,
          ),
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
                  ) => fallback,
                )
              else
                fallback,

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
                        color: dismissFill,
                        shape: BoxShape.circle,
                        border: isStandard
                            ? null
                            : Border.all(
                                color: foreground.withValues(alpha: .24),
                                width: .5,
                              ),
                      ),
                      child: Center(
                        child: LunaGlyph.close(size: 12, color: dismissInk),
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
