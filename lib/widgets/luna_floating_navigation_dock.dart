import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';

import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_surface.dart';

@immutable
class LunaDockDestination {
  const LunaDockDestination({
    required this.key,
    required this.label,
    required this.icon,
    this.progressIcon,
  });

  final Key key;
  final String label;
  final Widget Function(Color color, bool selected) icon;
  final Widget Function(Color color, double fill)? progressIcon;
}

/// Floating Liquid Glass capsule navigation dock modeled after FlClash /
/// prism_ui's tactile spring physics and integrated into Luna's Impeller
/// Liquid Glass pipeline.
///
/// Supports tap, horizontal drag, velocity-projected fling, rubber-band
/// overdrag stretch, velocity/braking jelly deformation, and fast-motion
/// downsampling with zero per-frame `saveLayer` or `ShaderMask` overhead.
class LunaFloatingNavigationDock extends StatefulWidget {
  const LunaFloatingNavigationDock({
    super.key,
    required this.destinations,
    required this.selectedIndex,
    required this.accentColor,
    required this.onSelected,
  });

  final List<LunaDockDestination> destinations;
  final int selectedIndex;
  final Color accentColor;
  final ValueChanged<int> onSelected;

  static const Key dockKey = Key('luna_floating_navigation_dock');
  static const double barHeight = 64.0;
  static const double _barPadding = 4.0;
  static const double _edgeMargin = 16.0;
  static const double _hitSlop = 8.0;
  static const double _maxItemExtent = 120.0;
  static const double _lensGrowth = 4.5;
  static const double _liftSnap = 0.96;
  static const double _liftRelease = 0.045;
  static const double _jellySpeed = 3.0;
  static const double _jellyStretch = 0.18;
  static const double _jellyBrake = 24.0;
  static const double _jellySquash = 0.13;
  static const double _jellyAspect = 1.25;
  static const double _overdrag = 0.34;
  static const double _pullLimit = 7 / 32;
  static const double _pullStretch = 0.45;
  static const double _pressGrowth = 0.032;
  static const Duration _flingProjection = Duration(milliseconds: 100);

  static double bottomMarginOf(BuildContext context) =>
      math.max(_edgeMargin, MediaQuery.paddingOf(context).bottom + 10.0);

  /// Bottom clearance scrollable tab bodies should leave so the final item
  /// scrolls cleanly above the floating dock.
  static double insetOf(BuildContext context) =>
      barHeight + bottomMarginOf(context) + 16.0;

  @override
  State<LunaFloatingNavigationDock> createState() =>
      _LunaFloatingNavigationDockState();
}

class _LunaFloatingNavigationDockState extends State<LunaFloatingNavigationDock>
    with
        TickerProviderStateMixin,
        LiquidGlassShaderState<LunaFloatingNavigationDock> {
  static final _trackSpring = SpringDescription.withDurationAndBounce(
    duration: const Duration(milliseconds: 120),
  );
  static final _pressSpring = SpringDescription.withDampingRatio(
    mass: 1.0,
    stiffness: 320.0,
    ratio: 0.62,
  );
  static final _followSpring = SpringDescription.withDampingRatio(
    mass: 1.0,
    stiffness: 980.0,
    ratio: 0.90,
  );
  static final _liftSpring = SpringDescription.withDurationAndBounce(
    duration: const Duration(milliseconds: 240),
  );
  static final _travelSpring = SpringDescription.withDurationAndBounce(
    duration: const Duration(milliseconds: 380),
    bounce: 0.16,
  );
  static final _jellySpring = SpringDescription.withDampingRatio(
    mass: 1.0,
    stiffness: 110.0,
    ratio: 0.44,
  );

  late final LunaSpringValue _lens = LunaSpringValue(
    this,
    _selectedIndex.toDouble(),
  );
  late final LunaSpringValue _lift = LunaSpringValue(this, 0.0);
  late final LunaSpringValue _swell = LunaSpringValue(this, 0.0);
  late final LunaSpringValue _stretch = LunaSpringValue(this, 0.0);
  late final LunaSpringValue _jelly = LunaSpringValue(
    this,
    0.0,
    rest: 3e-3,
  );
  final ValueNotifier<Offset?> _touchLocal = ValueNotifier<Offset?>(null);

  late final Listenable _barMotion = Listenable.merge(<Listenable>[
    _swell,
    _stretch,
  ]);
  late final Listenable _lensMotion = Listenable.merge(<Listenable>[
    _lens,
    _lift,
    _jelly,
  ]);
  late final Listenable _glassMotion = Listenable.merge(<Listenable>[
    _swell,
    _stretch,
    _lens,
    _lift,
    _touchLocal,
  ]);

  int? _pointer;
  int? _pressedIndex;
  double _pressX = 0.0;
  bool _dragging = false;
  bool _dropping = false;
  VelocityTracker? _tracker;
  double _barInnerWidth = 1.0;

  int get _count => widget.destinations.length;
  int get _lastIndex => math.max(0, _count - 1);
  int get _selectedIndex => widget.selectedIndex.clamp(0, _lastIndex);

  bool get _reduceMotion =>
      MediaQuery.maybeDisableAnimationsOf(context) ?? false;

  @override
  void initState() {
    super.initState();
    _lens
      ..addListener(_wobble)
      ..addListener(_dropLift);
    _lift.addListener(_dropLift);
  }

  @override
  void didUpdateWidget(covariant LunaFloatingNavigationDock oldWidget) {
    super.didUpdateWidget(oldWidget);
    final double target = _selectedIndex.toDouble();
    if (_pressedIndex == null && _lens.target != target) {
      _lens.springTo(target, _travelSpring, snap: _reduceMotion);
    }
  }

  @override
  void dispose() {
    _lens.dispose();
    _lift.dispose();
    _swell.dispose();
    _stretch.dispose();
    _jelly.dispose();
    _touchLocal.dispose();
    super.dispose();
  }

  static double _rubberBand(double overshoot, double limit) {
    if (limit <= 0) return 0.0;
    final double pull = 1.0 - 1.0 / (overshoot.abs() * 0.55 / limit + 1.0);
    return limit * pull * overshoot.sign;
  }

  static double _saturate(double value) =>
      1.0 - 2.0 / (math.exp(2.0 * value) + 1.0);

  void _wobble() {
    if (_reduceMotion) return;
    final double velocity = _lens.velocity;
    final double braking = math.max(0.0, -_lens.acceleration * velocity.sign);
    final double target =
        LunaFloatingNavigationDock._jellyStretch *
            _saturate(velocity.abs() / LunaFloatingNavigationDock._jellySpeed) -
        LunaFloatingNavigationDock._jellySquash *
            _saturate(braking / LunaFloatingNavigationDock._jellyBrake);
    if ((target - _jelly.target).abs() > 1e-4) {
      _jelly.springTo(target, _jellySpring);
    }
  }

  void _dropLift() {
    if (!_dropping ||
        _pointer != null ||
        _lift.value < LunaFloatingNavigationDock._liftSnap) {
      return;
    }
    if ((_lens.target - _lens.value).abs() >
        LunaFloatingNavigationDock._liftRelease) {
      return;
    }
    _dropping = false;
    _lift.springTo(0.0, _liftSpring, snap: _reduceMotion);
  }

  double _cellWidth(double innerWidth) =>
      _count <= 0 ? 1.0 : innerWidth / _count;

  double _positionAt(Offset localPosition) {
    final double cellW = _cellWidth(_barInnerWidth);
    final double dx =
        localPosition.dx - LunaFloatingNavigationDock._barPadding;
    final double raw = dx / cellW - 0.5;
    if (raw < 0.0) {
      return _rubberBand(raw, LunaFloatingNavigationDock._overdrag);
    }
    if (raw > _lastIndex) {
      return _lastIndex +
          _rubberBand(raw - _lastIndex, LunaFloatingNavigationDock._overdrag);
    }
    return raw;
  }

  int _indexAt(double position) => position.round().clamp(0, _lastIndex);

  void _handlePointerDown(PointerDownEvent event) {
    if (_pointer != null || event.buttons & kPrimaryButton == 0 || _count == 0) {
      return;
    }
    _pointer = event.pointer;
    _tracker = VelocityTracker.withKind(event.kind)
      ..addPosition(event.timeStamp, event.localPosition);
    _touchLocal.value = event.localPosition;
    _swell.springTo(1.0, _pressSpring, snap: _reduceMotion);

    final int index = _indexAt(_positionAt(event.localPosition));
    _pressedIndex = index;
    _pressX = event.localPosition.dx;
    _dragging = false;
    _dropping = false;
    _lift.springTo(1.0, _liftSpring, snap: _reduceMotion);
    _lens.springTo(index.toDouble(), _travelSpring, snap: _reduceMotion);
  }

  void _handlePointerMove(PointerMoveEvent event) {
    if (event.pointer != _pointer || _pressedIndex == null) return;
    _tracker?.addPosition(event.timeStamp, event.localPosition);
    _touchLocal.value = event.localPosition;

    if (!_dragging) {
      if ((event.localPosition.dx - _pressX).abs() < kTouchSlop) return;
      _dragging = true;
    }
    final double width =
        _barInnerWidth + LunaFloatingNavigationDock._barPadding * 2.0;
    final double overshoot =
        event.localPosition.dx - event.localPosition.dx.clamp(0.0, width);
    _stretch.springTo(
      _rubberBand(
        overshoot,
        LunaFloatingNavigationDock.barHeight *
            LunaFloatingNavigationDock._pullLimit,
      ),
      _trackSpring,
      snap: _reduceMotion,
    );
    final double position = _positionAt(event.localPosition);
    _lens.springTo(position, _followSpring, snap: _reduceMotion);
    final int index = _indexAt(position);
    if (index != _pressedIndex) {
      HapticFeedback.selectionClick();
      _pressedIndex = index;
    }
  }

  void _handlePointerEnd(PointerEvent event) {
    if (event.pointer != _pointer) return;
    _pointer = null;
    final VelocityTracker? tracker = _tracker;
    _tracker = null;

    if (event is PointerUpEvent && tracker != null && _dragging) {
      _applyFling(tracker.getVelocity().pixelsPerSecond.dx);
    }
    final int? target = _pressedIndex;
    _pressedIndex = null;
    _dragging = false;
    _dropping = true;

    final bool commit = event is PointerUpEvent && target != null;
    final int finalIndex = commit ? target : _selectedIndex;
    _lens.springTo(finalIndex.toDouble(), _travelSpring, snap: _reduceMotion);
    _stretch.springTo(0.0, _pressSpring, snap: _reduceMotion);
    _swell.springTo(0.0, _pressSpring, snap: _reduceMotion);
    _dropLift();
    if (_reduceMotion) {
      _lift.jumpTo(0.0);
    }

    if (commit && finalIndex != widget.selectedIndex) {
      HapticFeedback.selectionClick();
      widget.onSelected(finalIndex);
    }
  }

  void _applyFling(double velocityX) {
    final int? pressed = _pressedIndex;
    if (pressed == null) return;
    final double cellW = _cellWidth(_barInnerWidth);
    final double lead =
        velocityX /
        cellW *
        LunaFloatingNavigationDock._flingProjection.inMicroseconds /
        Duration.microsecondsPerSecond;
    final int projected = (_lens.target + lead)
        .round()
        .clamp(pressed - 1, pressed + 1)
        .clamp(0, _lastIndex);
    if (projected != pressed) {
      HapticFeedback.selectionClick();
      _pressedIndex = projected;
    }
  }

  LiquidGlassGeometry _resolveBarGeometry(Size boxSize) {
    final Rect barRect = (Offset.zero & boxSize).deflate(0.5);
    return LiquidGlassGeometry(
      barRect: barRect,
      barRadius: barRect.height * 0.5,
      touchLocal: _touchLocal.value,
      press: _swell.value.clamp(0.0, 1.0) * 0.45,
      focus: 0.08,
      rimIntensity: 0.72,
      frostStrength: 0.44,
      rimAngleRad: -0.18,
      rimSpread: 0.08,
    );
  }

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme prismScheme = prism.Theme.of(context).colorScheme;
    final double dpr = MediaQuery.devicePixelRatioOf(context);
    final double bottomMargin = LunaFloatingNavigationDock.bottomMarginOf(
      context,
    );
    final LunaGlassTone tone = LunaBackdropStyle.glassToneOf(context);
    final bool isLight = isStandard
        ? prismScheme.brightness == Brightness.light
        : tone == LunaGlassTone.light;
    final Color foreground = isStandard
        ? prismScheme.onSurface
        : LunaBackdropStyle.glassForegroundOf(context);
    final Color standardFill = LunaSurface.floatingFillOf(context);
    final BorderSide standardBorder = LunaSurface.floatingBorderSideOf(
      context,
      alwaysOnPureBlack: true,
    );
    final double maxDockWidth =
        _count * LunaFloatingNavigationDock._maxItemExtent +
        LunaFloatingNavigationDock._barPadding * 4.0;

    final List<BoxShadow> shadows = isStandard
        ? LunaSurface.floatingShadowsOf(context, prominent: true)
        : <BoxShadow>[
            BoxShadow(
              color: Colors.black.withValues(alpha: isLight ? 0.11 : 0.34),
              blurRadius: 26.0,
              offset: const Offset(0.0, 9.0),
            ),
            BoxShadow(
              color: Colors.black.withValues(alpha: isLight ? 0.05 : 0.18),
              blurRadius: 5.0,
              offset: const Offset(0.0, 2.0),
            ),
          ];
    final OutlinedBorder outerShape = isStandard
        ? prism.AppShape.full
        : const StadiumBorder();

    return Padding(
      padding: EdgeInsets.fromLTRB(
        LunaFloatingNavigationDock._edgeMargin,
        8.0,
        LunaFloatingNavigationDock._edgeMargin,
        bottomMargin,
      ),
      child: RepaintBoundary(
        child: Center(
          heightFactor: 1.0,
          child: _DockHitSlop(
            slop: LunaFloatingNavigationDock._hitSlop,
            child: ConstrainedBox(
              constraints: BoxConstraints(
                maxWidth: maxDockWidth,
                minHeight: LunaFloatingNavigationDock.barHeight,
                maxHeight: LunaFloatingNavigationDock.barHeight,
              ),
              child: AnimatedBuilder(
                animation: _barMotion,
                builder: (context, child) {
                  final double swell = _swell.value.clamp(-0.2, 1.2);
                  final double stretch = _stretch.value;
                  final double scaleBase =
                      1.0 + swell * LunaFloatingNavigationDock._pressGrowth;
                  final double stretchScaleX =
                      scaleBase *
                      (1.0 +
                          stretch.abs() /
                              math.max(_barInnerWidth, 120.0) *
                              LunaFloatingNavigationDock._pullStretch);
                  return Transform(
                    alignment: Alignment.center,
                    transform:
                        Matrix4.diagonal3Values(stretchScaleX, scaleBase, 1.0)
                          ..setTranslationRaw(stretch, 0.0, 0.0),
                    child: child,
                  );
                },
                child: DecoratedBox(
                  key: LunaFloatingNavigationDock.dockKey,
                  decoration: ShapeDecoration(
                    shape: outerShape,
                    shadows: shadows,
                  ),
                  child: ClipPath(
                    clipper: ShapeBorderClipper(shape: outerShape),
                    child: _wrapBarSurface(
                      isStandard: isStandard,
                      standardFill: standardFill,
                      standardBorder: standardBorder,
                      dpr: dpr,
                      child: Listener(
                        behavior: HitTestBehavior.opaque,
                        onPointerDown: _handlePointerDown,
                        onPointerMove: _handlePointerMove,
                        onPointerUp: _handlePointerEnd,
                        onPointerCancel: _handlePointerEnd,
                        child: Padding(
                          padding: const EdgeInsets.all(
                            LunaFloatingNavigationDock._barPadding,
                          ),
                          child: LayoutBuilder(
                            builder: (context, constraints) {
                              _barInnerWidth = math.max(
                                1.0,
                                constraints.maxWidth,
                              );
                              return Stack(
                                clipBehavior: Clip.none,
                                children: <Widget>[
                                  Positioned.fill(
                                    child: IgnorePointer(
                                      child: _CrystalLiquidLens(
                                        repaint: _lensMotion,
                                        lens: _lens,
                                        lift: _lift,
                                        jelly: _jelly,
                                        count: _count,
                                        isLight: isLight,
                                        standardFill: isStandard
                                            ? prismScheme.primaryContainer
                                            : null,
                                      ),
                                    ),
                                  ),
                                  // Tab items with smooth lens-proximity clarity
                                  Row(
                                    children: <Widget>[
                                      for (
                                        int i = 0;
                                        i < widget.destinations.length;
                                        i++
                                      )
                                        Expanded(
                                          child: _DockDestinationItem(
                                            destination:
                                                widget.destinations[i],
                                            index: i,
                                            selected: i == _selectedIndex,
                                            lens: _lens,
                                            lift: _lift,
                                            isLight: isLight,
                                            foreground: foreground,
                                            idleForeground: isStandard
                                                ? prismScheme.onSurfaceVariant
                                                : null,
                                            activeForeground: isStandard
                                                ? prismScheme.onPrimaryContainer
                                                : null,
                                            accent: widget.accentColor,
                                            onActivate: () {
                                              if (i != widget.selectedIndex) {
                                                HapticFeedback.selectionClick();
                                                widget.onSelected(i);
                                              }
                                            },
                                          ),
                                        ),
                                    ],
                                  ),
                                ],
                              );
                            },
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _wrapBarSurface({
    required bool isStandard,
    required Color standardFill,
    required BorderSide standardBorder,
    required double dpr,
    required Widget child,
  }) {
    if (isStandard) {
      return DecoratedBox(
        decoration: ShapeDecoration(
          color: standardFill,
          shape: prism.AppShape.full.copyWith(side: standardBorder),
        ),
        child: child,
      );
    }
    return LiquidGlassBackdrop(
      shader: glassShader,
      dpr: dpr,
      geometryBuilder: _resolveBarGeometry,
      repaint: _glassMotion,
      child: child,
    );
  }
}

/// Pure crystal sliding lens rendered cleanly inside the dock's outer
/// Impeller [LiquidGlassBackdrop].
///
/// Uses a single geometrically symmetrical Fresnel rim and uniform crystal
/// interior (avoiding nested-shader double-refraction skew and 8-bit gradient
/// banding on dark OLED backdrops).
class _CrystalLiquidLens extends StatelessWidget {
  const _CrystalLiquidLens({
    required this.repaint,
    required this.lens,
    required this.lift,
    required this.jelly,
    required this.count,
    required this.isLight,
    this.standardFill,
  });

  final Listenable repaint;
  final LunaSpringValue lens;
  final LunaSpringValue lift;
  final LunaSpringValue jelly;
  final int count;
  final bool isLight;
  final Color? standardFill;

  Rect _computeLensRect(Size size) {
    if (count <= 0 || size.isEmpty) return Rect.zero;
    final double cellW = size.width / count;
    final double pos = lens.value;
    final double l = lift.value.clamp(0.0, 1.15);
    final double j = jelly.value.clamp(-0.22, 0.28);

    final double growth = LunaFloatingNavigationDock._lensGrowth * l;
    final double width = ((cellW + growth * 1.4) * (1.0 + j)).clamp(
      cellW * 0.78,
      size.width + 4.0,
    );
    final double height =
        ((size.height + growth * 0.6) *
                (1.0 - j * LunaFloatingNavigationDock._jellyAspect))
            .clamp(size.height * 0.74, size.height + 4.0);

    final double centerX = (pos + 0.5) * cellW;
    return Rect.fromCenter(
      center: Offset(centerX, size.height * 0.5),
      width: width,
      height: height,
    );
  }

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      painter: _CrystalLensRimPainter(
        repaint: repaint,
        rectResolver: _computeLensRect,
        lift: lift,
        isLight: isLight,
        standardFill: standardFill,
      ),
    );
  }
}

/// Paints a geometrically symmetrical, banding-free pure crystal Liquid Glass
/// capsule with clean top-lit Fresnel rim highlights.
class _CrystalLensRimPainter extends CustomPainter {
  _CrystalLensRimPainter({
    required Listenable repaint,
    required this.rectResolver,
    required this.lift,
    required this.isLight,
    this.standardFill,
  }) : super(repaint: repaint);

  final Rect Function(Size size) rectResolver;
  final LunaSpringValue lift;
  final bool isLight;
  final Color? standardFill;

  @override
  void paint(Canvas canvas, Size size) {
    final Rect rect = rectResolver(size);
    if (rect.isEmpty) return;
    final double l = lift.value.clamp(0.0, 1.0);
    final double radius = rect.height * 0.5;
    final RRect pill = RRect.fromRectAndRadius(rect, Radius.circular(radius));

    final Color? tonal = standardFill;
    if (tonal != null) {
      final RSuperellipse superPill = RSuperellipse.fromRectAndRadius(
        rect,
        Radius.circular(radius),
      );
      canvas.drawRSuperellipse(
        superPill,
        Paint()..color = tonal.withValues(alpha: 0.94 + 0.06 * l),
      );
      return;
    }

    if (isLight) {
      // Centered soft floating shadow under the crystal lens on light glass.
      canvas.drawRRect(
        pill.shift(Offset(0.0, 1.6 + 0.8 * l)),
        Paint()
          ..color = Colors.black.withValues(alpha: 0.055 + 0.025 * l)
          ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 8.0),
      );
    }

    // Uniform pure colorless crystal fill (zero 8-bit gradient banding on dark
    // OLED, zero warm/pink tint, zero milky plastic opacity).
    canvas.drawRRect(
      pill,
      Paint()
        ..color = isLight
            ? Colors.white.withValues(alpha: 0.44 + 0.08 * l)
            : Colors.white.withValues(alpha: 0.078 + 0.032 * l),
    );

    // Symmetrical top-to-bottom optical Fresnel glass rim (zero tilt/skew).
    final RRect rimPill = RRect.fromRectAndRadius(
      rect.deflate(0.55),
      Radius.circular(math.max(0.0, radius - 0.55)),
    );
    final Paint rimPaint = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1.0
      ..shader = LinearGradient(
        begin: Alignment.topCenter,
        end: Alignment.bottomCenter,
        colors: isLight
            ? <Color>[
                Colors.white.withValues(alpha: 0.94),
                Colors.white.withValues(alpha: 0.36),
                Colors.black.withValues(alpha: 0.065),
              ]
            : <Color>[
                Colors.white.withValues(alpha: 0.36 + 0.12 * l),
                Colors.white.withValues(alpha: 0.10 + 0.04 * l),
                Colors.white.withValues(alpha: 0.18 + 0.06 * l),
              ],
        stops: const <double>[0.0, 0.52, 1.0],
      ).createShader(rect);
    canvas.drawRRect(rimPill, rimPaint);
  }

  @override
  bool shouldRepaint(covariant _CrystalLensRimPainter oldDelegate) =>
      oldDelegate.isLight != isLight ||
      oldDelegate.standardFill != standardFill;
}

class _DockDestinationItem extends StatelessWidget {
  const _DockDestinationItem({
    required this.destination,
    required this.index,
    required this.selected,
    required this.lens,
    required this.lift,
    required this.isLight,
    required this.foreground,
    this.idleForeground,
    this.activeForeground,
    required this.accent,
    required this.onActivate,
  });

  final LunaDockDestination destination;
  final int index;
  final bool selected;
  final LunaSpringValue lens;
  final LunaSpringValue lift;
  final bool isLight;
  final Color foreground;
  final Color? idleForeground;
  final Color? activeForeground;
  final Color accent;
  final VoidCallback onActivate;

  @override
  Widget build(BuildContext context) {
    final Color idleColor =
        idleForeground ?? foreground.withValues(alpha: isLight ? 0.58 : 0.62);
    // Keep high legibility on both light and dark backdrops.
    final Color activeColor = activeForeground ?? foreground;

    return Semantics(
      key: destination.key,
      button: true,
      selected: selected,
      label: destination.label,
      excludeSemantics: true,
      onTap: onActivate,
      child: AnimatedBuilder(
        animation: Listenable.merge(<Listenable>[lens, lift]),
        builder: (context, _) {
          final double proximity = (1.0 - (lens.value - index).abs()).clamp(
            0.0,
            1.0,
          );
          final double magnify =
              1.0 + 0.075 * proximity * lift.value.clamp(0.0, 1.0);
          final Color color = Color.lerp(idleColor, activeColor, proximity)!;
          return Transform.scale(
            scale: magnify,
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: <Widget>[
                destination.progressIcon?.call(color, proximity) ??
                    destination.icon(color, proximity > 0.5),
                const SizedBox(height: 2.0),
                Text(
                  destination.label,
                  maxLines: 1,
                  softWrap: false,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: color,
                    fontSize: 10.5,
                    height: 1.15,
                    fontWeight: proximity > 0.5
                        ? FontWeight.w700
                        : FontWeight.w500,
                  ),
                ),
              ],
            ),
          );
        },
      ),
    );
  }
}

class _DockHitSlop extends SingleChildRenderObjectWidget {
  const _DockHitSlop({required this.slop, super.child});

  final double slop;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderDockHitSlop(slop);

  @override
  void updateRenderObject(
    BuildContext context,
    _RenderDockHitSlop renderObject,
  ) {
    renderObject.slop = slop;
  }
}

class _RenderDockHitSlop extends RenderProxyBox {
  _RenderDockHitSlop(this.slop);

  double slop;

  @override
  bool hitTest(BoxHitTestResult result, {required Offset position}) {
    if (size.contains(position)) {
      return super.hitTest(result, position: position);
    }
    if (size.isEmpty || !(Offset.zero & size).inflate(slop).contains(position)) {
      return false;
    }
    final double radius = size.shortestSide * 0.5;
    final Offset clamped = Offset(
      position.dx.clamp(radius, math.max(radius, size.width - radius)),
      size.height * 0.5,
    );
    if (!hitTestChildren(result, position: clamped)) return false;
    result.add(BoxHitTestEntry(this, position));
    return true;
  }
}
