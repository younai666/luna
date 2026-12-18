part of 'liquid_glass_surface.dart';

/// True refractive iOS-26 Crystal Liquid Glass circular button with finger-tracked
/// optical lens indentation, spring viscoelastic squish, and decaying capillary
/// release ripple. Consumes 0% idle GPU/CPU when resting.
class LiquidGlassCircleButton extends StatefulWidget {
  const LiquidGlassCircleButton({
    super.key,
    required this.child,
    required this.onTap,
    this.size = 46.0,
    this.rimIntensity = 0.68,
    this.bodyAlpha = 0.36,
    this.rimAngleRad = 0.0,
    this.rimSpread = 0.0,
    this.accentTint = 0.0,
    this.motion = LiquidButtonMotion.dropletSquish,
    this.semanticsLabel,
  });

  final Widget child;
  final VoidCallback onTap;
  final double size;
  final double rimIntensity;
  final double bodyAlpha;
  final double rimAngleRad;
  final double rimSpread;
  final double accentTint;
  final LiquidButtonMotion motion;
  final String? semanticsLabel;

  @override
  State<LiquidGlassCircleButton> createState() =>
      _LiquidGlassCircleButtonState();
}

class _LiquidGlassCircleButtonState extends State<LiquidGlassCircleButton>
    with
        TickerProviderStateMixin,
        WidgetsBindingObserver,
        LiquidGlassShaderState<LiquidGlassCircleButton> {
  static const SpringDescription _pressSpring = SpringDescription(
    mass: 1.0,
    stiffness: 520.0,
    damping: 32.0,
  );
  static const SpringDescription _releaseSpring = SpringDescription(
    mass: 1.0,
    stiffness: 340.0,
    damping: 18.5,
  );
  static const Tolerance _springTolerance = Tolerance(
    distance: 0.003,
    velocity: 0.015,
  );

  late final AnimationController _pressController;
  late final AnimationController _impulseController;
  late final ValueNotifier<Offset> _touchLocal;
  late final Listenable _motionListenable;

  bool _isAppActive = true;
  bool _tickersEnabled = true;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _isAppActive =
        (WidgetsBinding.instance.lifecycleState ?? AppLifecycleState.resumed) ==
        AppLifecycleState.resumed;

    _pressController = AnimationController.unbounded(vsync: this, value: 0.0);
    _impulseController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 520),
    );
    _touchLocal = ValueNotifier<Offset>(
      Offset(widget.size * 0.5 + 4.0, widget.size * 0.5 + 4.0),
    );
    _motionListenable = Listenable.merge(<Listenable>[
      _pressController,
      _impulseController,
      _touchLocal,
    ]);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final bool enabled = TickerMode.valuesOf(context).enabled;
    if (_tickersEnabled != enabled) {
      _tickersEnabled = enabled;
      if (!enabled) _settleTransientAnimations();
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final bool active = state == AppLifecycleState.resumed;
    if (_isAppActive != active) {
      _isAppActive = active;
      if (!active) _settleTransientAnimations();
    }
  }

  void _settleTransientAnimations() {
    if (_pressController.isAnimating || _pressController.value != 0.0) {
      _pressController.value = 0.0;
    }
    if (_impulseController.isAnimating || _impulseController.value != 0.0) {
      _impulseController.value = 0.0;
    }
  }

  void _animatePress(bool pressed) {
    if (!_tickersEnabled ||
        !_isAppActive ||
        MediaQuery.disableAnimationsOf(context)) {
      _pressController.value = pressed ? 1.0 : 0.0;
      return;
    }
    final double start = _pressController.value.clamp(-0.25, 1.25);
    _pressController.animateWith(
      SpringSimulation(
        pressed ? _pressSpring : _releaseSpring,
        start,
        pressed ? 1.0 : 0.0,
        _pressController.velocity,
        tolerance: _springTolerance,
        snapToEnd: true,
      ),
    );
  }

  void _handleTapDown(TapDownDetails details) {
    _touchLocal.value = details.localPosition;
    _animatePress(true);
  }

  void _handleTap() {
    HapticFeedback.selectionClick();
    if (_tickersEnabled &&
        _isAppActive &&
        !MediaQuery.disableAnimationsOf(context)) {
      _impulseController.forward(from: 0.0);
    }
    widget.onTap();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _pressController.dispose();
    _impulseController.dispose();
    _touchLocal.dispose();
    super.dispose();
  }

  LiquidGlassGeometry _resolveGeometry(Size boxSize) {
    final double p = _pressController.value.clamp(-0.22, 1.15);
    final double imp = _impulseController.value;
    final double rippleEnv = (imp > 0.001 && imp < 0.999)
        ? math.sin(imp * math.pi) * math.exp(-imp * 2.4)
        : 0.0;
    final double jelly = (imp > 0.001 && imp < 0.999)
        ? math.sin(imp * math.pi * 2.6) * math.exp(-imp * 3.8)
        : 0.0;

    double sx;
    double sy;
    switch (widget.motion) {
      case LiquidButtonMotion.dropletSquish:
        sx = 1.0 + 0.045 * p + 0.042 * jelly;
        sy = 1.0 - 0.065 * p - 0.042 * jelly;
      case LiquidButtonMotion.composeJelly:
        sx = 1.0 + 0.060 * p + 0.052 * jelly;
        sy = 1.0 - 0.080 * p - 0.052 * jelly;
    }

    final double baseW = widget.size;
    final double baseH = widget.size;
    final double w = (baseW * sx).clamp(baseW * 0.84, boxSize.width - 1.0);
    final double h = (baseH * sy).clamp(baseH * 0.84, boxSize.height - 1.0);
    final Offset center = Offset(boxSize.width * 0.5, boxSize.height * 0.5);
    final Rect barRect = Rect.fromCenter(center: center, width: w, height: h);

    return LiquidGlassGeometry(
      barRect: barRect,
      barRadius: math.min(w, h) * 0.5,
      touchLocal: _touchLocal.value,
      timeRadians: imp * math.pi * 0.9,
      press: p.clamp(0.0, 1.0),
      focus: 0.04,
      ripple: rippleEnv,
      rimIntensity: widget.rimIntensity,
      frostStrength: 0.36,
      rimAngleRad: widget.rimAngleRad,
      rimSpread: widget.rimSpread,
      accentTint: widget.accentTint,
    );
  }

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    if (isStandard) {
      return Semantics(
        button: true,
        label: widget.semanticsLabel,
        child: SizedBox(
          width: widget.size,
          height: widget.size,
          child: DecoratedBox(
            decoration: ShapeDecoration(
              shape: const CircleBorder(),
              shadows: LunaSurface.floatingShadowsOf(context),
            ),
            child: prism.PressSurface(
              fill: LunaSurface.floatingFillOf(context),
              shape: const CircleBorder(),
              side: LunaSurface.floatingBorderSideOf(
                context,
                alwaysOnPureBlack: true,
              ),
              clipsChild: true,
              onPressed: () {
                HapticFeedback.selectionClick();
                widget.onTap();
              },
              child: Center(child: widget.child),
            ),
          ),
        ),
      );
    }

    final double dpr = MediaQuery.devicePixelRatioOf(context);
    // Small internal padding allows viscoelastic squash/stretch inside the
    // glass shader without changing the button's external layout footprint.
    const double pad = 4.0;

    return Semantics(
      button: true,
      label: widget.semanticsLabel,
      child: SizedBox(
        width: widget.size,
        height: widget.size,
        child: OverflowBox(
          minWidth: widget.size + pad * 2.0,
          maxWidth: widget.size + pad * 2.0,
          minHeight: widget.size + pad * 2.0,
          maxHeight: widget.size + pad * 2.0,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTapDown: _handleTapDown,
            onTapUp: (_) => _animatePress(false),
            onTapCancel: () => _animatePress(false),
            onTap: _handleTap,
            child: LiquidGlassBackdrop(
              shader: glassShader,
              dpr: dpr,
              geometryBuilder: _resolveGeometry,
              repaint: _motionListenable,
              child: Center(
                child: AnimatedBuilder(
                  animation: _motionListenable,
                  child: widget.child,
                  builder: (BuildContext context, Widget? child) {
                    final double p = _pressController.value.clamp(-0.2, 1.1);
                    final double imp = _impulseController.value;
                    final double iconScale = 1.0 - 0.055 * p;
                    final double iconAngle =
                        widget.motion == LiquidButtonMotion.composeJelly
                        ? -0.20 *
                              math.sin(imp * math.pi * 2.0) *
                              math.exp(-imp * 2.8)
                        : 0.0;
                    final double iconShiftY =
                        (widget.motion == LiquidButtonMotion.composeJelly
                            ? -1.8
                            : -1.1) *
                        math.sin(imp * math.pi);

                    return Transform.translate(
                      offset: Offset(0.0, iconShiftY),
                      child: Transform.rotate(
                        angle: iconAngle,
                        child: Transform.scale(scale: iconScale, child: child),
                      ),
                    );
                  },
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Auto-sizing true Impeller refractive Liquid Glass card/panel with per-card
/// specular lighting angle & spread (`rimAngleRad`, `rimSpread`, `accentTint`)
/// so grouped cards on OLED pure black have organic, non-repetitive rim light.
///
/// Consumes 0% idle GPU/CPU when resting; responds with gentle finger-tracked
/// optical indentation and spring release when [interactive] or [onTap] is set.
class LiquidGlassCard extends StatefulWidget {
  const LiquidGlassCard({
    super.key,
    required this.child,
    this.borderRadius = 26.0,
    this.rimIntensity = 0.68,
    this.frostStrength = 0.42,
    this.rimAngleRad = 0.0,
    this.rimSpread = 0.0,
    this.accentTint = 0.0,
    this.focus = 0.05,
    this.overlayStyle = LiquidGlassOverlayStyle.none,
    this.padding = EdgeInsets.zero,
    this.interactive = false,
    this.onTap,
    this.semanticsLabel,
  });

  final Widget child;
  final double borderRadius;
  final double rimIntensity;
  final double frostStrength;
  final double rimAngleRad;
  final double rimSpread;
  final double accentTint;
  final double focus;

  /// Controls how a floating surface transmits the backdrop beneath its labels.
  final LiquidGlassOverlayStyle overlayStyle;
  final EdgeInsetsGeometry padding;
  final bool interactive;
  final VoidCallback? onTap;
  final String? semanticsLabel;

  @override
  State<LiquidGlassCard> createState() => _LiquidGlassCardState();
}

class _LiquidGlassCardState extends State<LiquidGlassCard>
    with TickerProviderStateMixin, LiquidGlassShaderState<LiquidGlassCard> {
  static const SpringDescription _pressSpring = SpringDescription(
    mass: 1.0,
    stiffness: 480.0,
    damping: 30.0,
  );
  static const SpringDescription _releaseSpring = SpringDescription(
    mass: 1.0,
    stiffness: 310.0,
    damping: 19.0,
  );
  static const Tolerance _springTolerance = Tolerance(
    distance: 0.003,
    velocity: 0.015,
  );

  late final AnimationController _pressController;
  late final AnimationController _rippleController;
  late final ValueNotifier<Offset?> _touchLocal;
  late final Listenable _motionListenable;

  @override
  void initState() {
    super.initState();
    _pressController = AnimationController.unbounded(vsync: this, value: 0.0);
    _rippleController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 480),
    );
    _touchLocal = ValueNotifier<Offset?>(null);
    _motionListenable = Listenable.merge(<Listenable>[
      _pressController,
      _rippleController,
      _touchLocal,
    ]);
  }

  void _animatePress(bool pressed) {
    if (MediaQuery.disableAnimationsOf(context)) {
      _pressController.value = pressed ? 1 : 0;
      return;
    }
    final double start = _pressController.value.clamp(-0.18, 1.15);
    _pressController.animateWith(
      SpringSimulation(
        pressed ? _pressSpring : _releaseSpring,
        start,
        pressed ? 1.0 : 0.0,
        _pressController.velocity,
        tolerance: _springTolerance,
        snapToEnd: true,
      ),
    );
  }

  @override
  void dispose() {
    _pressController.dispose();
    _rippleController.dispose();
    _touchLocal.dispose();
    super.dispose();
  }

  LiquidGlassGeometry _resolveGeometry(Size boxSize) {
    final double p = _pressController.value.clamp(-0.18, 1.12);
    final double imp = _rippleController.value;
    final double rippleEnv = (imp > 0.001 && imp < 0.999)
        ? math.sin(imp * math.pi) * math.exp(-imp * 2.4)
        : 0.0;
    final Rect barRect = Rect.fromLTWH(
      0.5,
      0.5,
      math.max(2.0, boxSize.width - 1.0),
      math.max(2.0, boxSize.height - 1.0),
    );
    final double clampedRadius = widget.borderRadius.clamp(
      0.0,
      math.min(barRect.width, barRect.height) * 0.5,
    );
    return LiquidGlassGeometry(
      barRect: barRect,
      barRadius: clampedRadius,
      touchLocal: _touchLocal.value,
      timeRadians: imp * math.pi * 0.85,
      press: p.clamp(0.0, 1.0),
      focus: widget.focus,
      ripple: rippleEnv,
      rimIntensity: widget.rimIntensity,
      frostStrength: widget.frostStrength,
      rimAngleRad: widget.rimAngleRad,
      rimSpread: widget.rimSpread,
      accentTint: widget.accentTint,
      overlayStyle: widget.overlayStyle,
    );
  }

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final bool isInteractive = widget.interactive || widget.onTap != null;
    if (isStandard) {
      final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
      final bool overWallpaper = LunaBackdropStyle.hasWallpaperOf(context);
      final prism.SurfaceLevel nextLevel =
          widget.overlayStyle == LiquidGlassOverlayStyle.frosted
          ? prism.SurfaceLevel.floatingOf(scheme)
          : context.raisedSurfaceLevel;
      final Color base = nextLevel.colorOf(scheme);
      final Color fill = switch (widget.overlayStyle) {
        LiquidGlassOverlayStyle.clear => scheme.scrim.withValues(alpha: 0.56),
        LiquidGlassOverlayStyle.frosted => base.withValues(
          alpha: scheme.brightness == Brightness.dark ? 0.90 : 0.94,
        ),
        LiquidGlassOverlayStyle.none =>
          overWallpaper
              ? base.withValues(
                  alpha: scheme.brightness == Brightness.dark ? 0.84 : 0.88,
                )
              : base,
      };
      final BorderSide side =
          overWallpaper || widget.overlayStyle == LiquidGlassOverlayStyle.frosted
          ? BorderSide(
              color: scheme.outlineVariant.withValues(
                alpha: scheme.brightness == Brightness.dark ? 0.30 : 0.22,
              ),
              width: 0.65,
            )
          : BorderSide.none;
      final RoundedSuperellipseBorder shape = prism.AppShape.all(
        widget.borderRadius,
      );
      final EdgeInsets resolvedPadding = widget.padding.resolve(
        Directionality.of(context),
      );
      Widget content = prism.PressSurface(
        fill: fill,
        shape: shape,
        side: side,
        padding: resolvedPadding,
        inert: !isInteractive,
        showsHover: isInteractive,
        clipsChild: true,
        onPressed: widget.onTap == null
            ? null
            : () {
                HapticFeedback.selectionClick();
                widget.onTap!();
              },
        child: prism.SurfaceScope(level: nextLevel, child: widget.child),
      );
      if (widget.semanticsLabel != null) {
        content = Semantics(
          button: widget.onTap != null,
          label: widget.semanticsLabel,
          child: content,
        );
      }
      return content;
    }

    final double dpr = MediaQuery.devicePixelRatioOf(context);
    Widget content = LiquidGlassBackdrop(
      shader: glassShader,
      dpr: dpr,
      geometryBuilder: _resolveGeometry,
      repaint: _motionListenable,
      child: ClipRRect(
        borderRadius: BorderRadius.circular(widget.borderRadius),
        child: Padding(padding: widget.padding, child: widget.child),
      ),
    );

    if (isInteractive) {
      content = AnimatedBuilder(
        animation: _pressController,
        child: content,
        builder: (BuildContext context, Widget? child) {
          final double p = _pressController.value.clamp(-0.15, 1.1);
          final double scale = 1.0 - 0.014 * p;
          return Transform.scale(scale: scale, child: child);
        },
      );
      content = GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTapDown: (TapDownDetails d) {
          _touchLocal.value = d.localPosition;
          _animatePress(true);
        },
        onTapUp: (_) {
          _animatePress(false);
          if (!MediaQuery.disableAnimationsOf(context)) {
            _rippleController.forward(from: 0.0);
          }
        },
        onTapCancel: () => _animatePress(false),
        onTap: widget.onTap == null
            ? null
            : () {
                HapticFeedback.selectionClick();
                widget.onTap!();
              },
        child: content,
      );
    }

    if (widget.semanticsLabel != null) {
      content = Semantics(
        button: widget.onTap != null,
        label: widget.semanticsLabel,
        child: content,
      );
    }
    return content;
  }
}
