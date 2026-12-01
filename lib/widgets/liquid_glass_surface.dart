import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';

import 'package:luna/theme/luna_theme.dart';

/// Shared loader/cache for Luna's Impeller optical shaders (`liquid_glass.frag`
/// and `soft_scroll_edge.frag`) so all controls reuse compiled GPU programs.
class LiquidGlassShaderCache {
  const LiquidGlassShaderCache._();

  static Future<ui.FragmentProgram>? _glassFuture;
  static ui.FragmentProgram? _glassCached;

  static Future<ui.FragmentProgram>? _softEdgeFuture;
  static ui.FragmentProgram? _softEdgeCached;

  static ui.FragmentProgram? get cached => _glassCached;
  static ui.FragmentProgram? get softEdgeCached => _softEdgeCached;

  static Future<ui.FragmentProgram?> load() {
    if (_glassCached != null) {
      return SynchronousFuture<ui.FragmentProgram?>(_glassCached);
    }
    return _loadGlassFromAsset();
  }

  static Future<ui.FragmentProgram?> loadSoftEdge() {
    if (_softEdgeCached != null) {
      return SynchronousFuture<ui.FragmentProgram?>(_softEdgeCached);
    }
    return _loadSoftEdgeFromAsset();
  }

  static Future<void> preloadAll() async {
    await Future.wait<ui.FragmentProgram?>(<Future<ui.FragmentProgram?>>[
      load(),
      loadSoftEdge(),
    ]);
  }

  static Future<ui.FragmentProgram?> _loadGlassFromAsset() async {
    try {
      _glassFuture ??= ui.FragmentProgram.fromAsset(
        'shaders/liquid_glass.frag',
      );
      _glassCached = await _glassFuture!;
      return _glassCached;
    } catch (_) {
      _glassFuture = null;
      return null;
    }
  }

  static Future<ui.FragmentProgram?> _loadSoftEdgeFromAsset() async {
    try {
      _softEdgeFuture ??= ui.FragmentProgram.fromAsset(
        'shaders/soft_scroll_edge.frag',
      );
      _softEdgeCached = await _softEdgeFuture!;
      return _softEdgeCached;
    } catch (_) {
      _softEdgeFuture = null;
      return null;
    }
  }
}

/// Distinct tactile liquid micro-motion personalities for circular glass buttons.
enum LiquidButtonMotion {
  /// Gentle viscoelastic droplet squish & elastic release (sidebar trigger).
  dropletSquish,

  /// Playful anisotropic jelly squish + brief pen-dip tilt (new chat).
  composeJelly,
}

/// Per-frame local logical geometry & optical state fed into
/// [LiquidGlassBackdrop] and transformed into exact physical backdrop space
/// during [RenderObject.paint] with zero 1-frame lag.
@immutable
class LiquidGlassGeometry {
  const LiquidGlassGeometry({
    required this.barRect,
    required this.barRadius,
    this.menuRect = const Rect.fromLTWH(0.0, 0.0, 2.0, 2.0),
    this.menuRadius = 1.0,
    this.menuVisibility = 0.0,
    this.sminK = 0.0,
    this.touchLocal,
    this.timeRadians = 0.0,
    this.press = 0.0,
    this.focus = 0.0,
    this.ripple = 0.0,
    this.rimIntensity = 0.72,
    this.frostStrength = 0.42,
    this.rimAngleRad = 0.0,
    this.rimSpread = 0.0,
    this.accentTint = 0.0,
  });

  final Rect barRect;
  final double barRadius;
  final Rect menuRect;
  final double menuRadius;
  final double menuVisibility;
  final double sminK;
  final Offset? touchLocal;
  final double timeRadians;
  final double press;
  final double focus;
  final double ripple;
  final double rimIntensity;
  final double frostStrength;
  final double rimAngleRad;
  final double rimSpread;
  final double accentTint;
}

typedef LiquidGlassGeometryBuilder = LiquidGlassGeometry Function(Size size);

class _LunaLayoutShiftNotifier extends ChangeNotifier {
  void trigger() => notifyListeners();
}

/// Global reference-counted fast-motion gate used during fluid droplet
/// expansion/retraction or heavy layout shifts so stacked Liquid Glass cards
/// temporarily drop from 11-tap blur sampling to 1-tap crystal sampling for
/// locked 120Hz frame pacing, restoring full multi-tap frost the instant
/// motion settles. Also broadcasts [layoutListenable] whenever an ancestor or
/// sibling changes height so every [RenderLiquidGlassBackdrop] stays pixel-locked.
class LiquidGlassFastMotion {
  const LiquidGlassFastMotion._();

  static final ValueNotifier<int> _activeCount = ValueNotifier<int>(0);
  static final _LunaLayoutShiftNotifier _layoutShift =
      _LunaLayoutShiftNotifier();

  static bool get isActive => _activeCount.value > 0;
  static ValueListenable<int> get listenable => _activeCount;
  static Listenable get layoutListenable => _layoutShift;

  static void enter() {
    _activeCount.value = _activeCount.value + 1;
  }

  static void exit() {
    final int next = _activeCount.value - 1;
    _activeCount.value = next < 0 ? 0 : next;
    _layoutShift.trigger();
  }

  static void notifyLayoutShift() {
    _layoutShift.trigger();
  }
}

/// Propagates ancestor transform/scroll animations (such as route slide
/// transitions, sidebar parallax shifts, AND inner scroll controllers) down to
/// nested [LiquidGlassBackdrop] widgets so every optical SDF stays pixel-locked.
///
/// Nested scopes automatically compose with outer scopes instead of shadowing them.
class LiquidGlassTransformScope extends InheritedWidget {
  const LiquidGlassTransformScope({
    super.key,
    required this.repaint,
    this.isFastTransition,
    required super.child,
  });

  final Listenable repaint;

  /// Optional predicate returning `true` while an enclosing fullscreen route
  /// transition is actively sliding, allowing nested glass surfaces to drop
  /// from 11-tap to 1-tap backdrop sampling for silky 120Hz frame pacing.
  final bool Function()? isFastTransition;

  /// Collects every enclosing [LiquidGlassTransformScope.repaint] so nested
  /// scopes (e.g. page route transition + inner ScrollController) both drive
  /// repaints without shadowing one another.
  static List<Listenable> allOf(BuildContext context) {
    context.dependOnInheritedWidgetOfExactType<LiquidGlassTransformScope>();
    final List<Listenable> collected = <Listenable>[];
    context.visitAncestorElements((Element element) {
      final Widget widget = element.widget;
      if (widget is LiquidGlassTransformScope &&
          !collected.contains(widget.repaint)) {
        collected.add(widget.repaint);
      }
      return true;
    });
    return collected;
  }

  /// Collects any enclosing fast-transition predicates.
  static List<bool Function()> fastPredicatesOf(BuildContext context) {
    final List<bool Function()> predicates = <bool Function()>[];
    context.visitAncestorElements((Element element) {
      final Widget widget = element.widget;
      if (widget is LiquidGlassTransformScope &&
          widget.isFastTransition != null) {
        predicates.add(widget.isFastTransition!);
      }
      return true;
    });
    return predicates;
  }

  @override
  bool updateShouldNotify(covariant LiquidGlassTransformScope oldWidget) {
    return oldWidget.repaint != repaint ||
        oldWidget.isFastTransition != isFastTransition;
  }
}

/// Precision RenderBox host that applies `shaders/liquid_glass.frag` directly
/// through Impeller's `BackdropFilterLayer(ImageFilter.shader)`.
///
/// Computes exact physical screen-space coordinates via `getTransformTo(null)`
/// on every paint frame (zero post-frame callback lag, automatically tracks
/// keyboard insets, `AnimatedSize`, scroll, and ancestor `Transform`s).
/// Gracefully falls back to a translucent vector surface when Impeller
/// shader image filters are unavailable (such as headless Skia widget tests).
class LiquidGlassBackdrop extends SingleChildRenderObjectWidget {
  const LiquidGlassBackdrop({
    super.key,
    required this.shader,
    required this.dpr,
    required this.geometryBuilder,
    this.repaint,
    super.child,
  });

  final ui.FragmentShader? shader;
  final double dpr;
  final LiquidGlassGeometryBuilder geometryBuilder;
  final Listenable? repaint;

  @override
  RenderLiquidGlassBackdrop createRenderObject(BuildContext context) {
    return RenderLiquidGlassBackdrop(
      shader: shader,
      dpr: dpr,
      geometryBuilder: geometryBuilder,
      repaint: repaint,
      tone: LunaBackdropStyle.glassToneOf(context),
      ancestorRepaints: LiquidGlassTransformScope.allOf(context),
      fastPredicates: LiquidGlassTransformScope.fastPredicatesOf(context),
    );
  }

  @override
  void updateRenderObject(
    BuildContext context,
    covariant RenderLiquidGlassBackdrop renderObject,
  ) {
    renderObject
      ..shader = shader
      ..dpr = dpr
      ..geometryBuilder = geometryBuilder
      ..repaint = repaint
      ..tone = LunaBackdropStyle.glassToneOf(context)
      ..ancestorRepaints = LiquidGlassTransformScope.allOf(context)
      ..fastPredicates = LiquidGlassTransformScope.fastPredicatesOf(context);
  }
}

/// RenderObject backing [LiquidGlassBackdrop] that evaluates the optical
/// Liquid Glass shader in exact physical screen coordinates during `paint`.
class RenderLiquidGlassBackdrop extends RenderProxyBox {
  RenderLiquidGlassBackdrop({
    required ui.FragmentShader? shader,
    required double dpr,
    required LiquidGlassGeometryBuilder geometryBuilder,
    required Listenable? repaint,
    LunaGlassTone tone = LunaGlassTone.ambient,
    List<Listenable> ancestorRepaints = const <Listenable>[],
    List<bool Function()> fastPredicates = const <bool Function()>[],
  }) {
    _shader = shader;
    _dpr = dpr;
    _geometryBuilder = geometryBuilder;
    _repaint = repaint;
    _tone = tone;
    _ancestorRepaints = ancestorRepaints;
    _fastPredicates = fastPredicates;
  }

  static final Paint _fallbackFillPaint = Paint()
    ..color = const Color(0x40121216);
  static final Paint _lightFallbackFillPaint = Paint()
    ..color = const Color(0xA3FFFFFF);
  static final Paint _darkOverLightFallbackFillPaint = Paint()
    ..color = const Color(0xDE171920);
  static final Paint _lightFallbackRimPaint = Paint()
    ..style = PaintingStyle.stroke
    ..strokeWidth = 0.85
    ..color = const Color(0x261C1610);
  static final Paint _fallbackRimPaint = Paint()
    ..style = PaintingStyle.stroke
    ..strokeWidth = 0.85
    ..color = const Color(0x2EFFFFFF);

  final LayerHandle<ClipRectLayer> _clipLayerHandle =
      LayerHandle<ClipRectLayer>();
  final LayerHandle<BackdropFilterLayer> _backdropLayerHandle =
      LayerHandle<BackdropFilterLayer>();

  ui.FragmentShader? _shader;
  set shader(ui.FragmentShader? value) {
    if (_shader == value) return;
    _shader = value;
    markNeedsPaint();
  }

  late LunaGlassTone _tone;
  set tone(LunaGlassTone value) {
    if (_tone == value) return;
    _tone = value;
    markNeedsPaint();
  }

  late double _dpr;
  set dpr(double value) {
    if (_dpr == value) return;
    _dpr = value;
    markNeedsPaint();
  }

  late LiquidGlassGeometryBuilder _geometryBuilder;
  set geometryBuilder(LiquidGlassGeometryBuilder value) {
    _geometryBuilder = value;
    markNeedsPaint();
  }

  Listenable? _repaint;
  set repaint(Listenable? value) {
    if (_repaint == value) return;
    if (attached) {
      _repaint?.removeListener(markNeedsPaint);
    }
    _repaint = value;
    if (attached) {
      _repaint?.addListener(markNeedsPaint);
    }
    markNeedsPaint();
  }

  List<Listenable> _ancestorRepaints = const <Listenable>[];
  set ancestorRepaints(List<Listenable> value) {
    if (listEquals(_ancestorRepaints, value)) return;
    if (attached) {
      for (final Listenable l in _ancestorRepaints) {
        l.removeListener(markNeedsPaint);
      }
    }
    _ancestorRepaints = value;
    if (attached) {
      for (final Listenable l in _ancestorRepaints) {
        l.addListener(markNeedsPaint);
      }
    }
    markNeedsPaint();
  }

  List<bool Function()> _fastPredicates = const <bool Function()>[];
  set fastPredicates(List<bool Function()> value) {
    _fastPredicates = value;
  }

  bool get _isFastTransitionActive {
    if (LiquidGlassFastMotion.isActive) return true;
    for (final bool Function() pred in _fastPredicates) {
      if (pred()) return true;
    }
    return false;
  }

  @override
  bool get alwaysNeedsCompositing => true;

  @override
  void attach(PipelineOwner owner) {
    super.attach(owner);
    LiquidGlassFastMotion.listenable.addListener(markNeedsPaint);
    LiquidGlassFastMotion.layoutListenable.addListener(markNeedsPaint);
    _repaint?.addListener(markNeedsPaint);
    for (final Listenable l in _ancestorRepaints) {
      l.addListener(markNeedsPaint);
    }
  }

  @override
  void detach() {
    LiquidGlassFastMotion.listenable.removeListener(markNeedsPaint);
    LiquidGlassFastMotion.layoutListenable.removeListener(markNeedsPaint);
    _repaint?.removeListener(markNeedsPaint);
    for (final Listenable l in _ancestorRepaints) {
      l.removeListener(markNeedsPaint);
    }
    super.detach();
  }

  @override
  void dispose() {
    _clipLayerHandle.layer = null;
    _backdropLayerHandle.layer = null;
    super.dispose();
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    if (size.isEmpty) {
      super.paint(context, offset);
      return;
    }

    final LiquidGlassGeometry g = _geometryBuilder(size);
    final ui.FragmentShader? activeShader = _shader;

    if (activeShader != null && ui.ImageFilter.isShaderFilterSupported) {
      final Matrix4 transform = getTransformTo(null);
      final Offset origin = MatrixUtils.transformPoint(transform, Offset.zero);
      final Offset dxVec =
          MatrixUtils.transformPoint(transform, const Offset(1.0, 0.0)) -
          origin;
      final Offset dyVec =
          MatrixUtils.transformPoint(transform, const Offset(0.0, 1.0)) -
          origin;
      final double scaleX = dxVec.distance > 0.001 ? dxVec.distance : 1.0;
      final double scaleY = dyVec.distance > 0.001 ? dyVec.distance : 1.0;
      final double avgScale = (scaleX + scaleY) * 0.5;
      final double effectiveDpr = math.max(_dpr * avgScale, 1.0);

      Offset toPhys(Offset local) {
        final Offset global = MatrixUtils.transformPoint(transform, local);
        return Offset(global.dx * _dpr, global.dy * _dpr);
      }

      final Offset barCenterPx = toPhys(g.barRect.center);
      final double barHwPx = g.barRect.width * 0.5 * scaleX * _dpr;
      final double barHhPx = g.barRect.height * 0.5 * scaleY * _dpr;

      final Offset menuCenterPx = toPhys(g.menuRect.center);
      final double menuHwPx = g.menuRect.width * 0.5 * scaleX * _dpr;
      final double menuHhPx = g.menuRect.height * 0.5 * scaleY * _dpr;

      final Offset touchPx = toPhys(g.touchLocal ?? g.barRect.center);

      activeShader
        ..setFloat(0, 0.0) // engine-populated uSize.x
        ..setFloat(1, 0.0) // engine-populated uSize.y
        ..setFloat(2, g.timeRadians)
        ..setFloat(3, touchPx.dx)
        ..setFloat(4, touchPx.dy)
        ..setFloat(5, g.press)
        ..setFloat(6, g.focus)
        ..setFloat(7, effectiveDpr)
        ..setFloat(8, barCenterPx.dx)
        ..setFloat(9, barCenterPx.dy)
        ..setFloat(10, barHwPx)
        ..setFloat(11, barHhPx)
        ..setFloat(12, menuCenterPx.dx)
        ..setFloat(13, menuCenterPx.dy)
        ..setFloat(14, menuHwPx)
        ..setFloat(15, menuHhPx)
        ..setFloat(16, g.barRadius * avgScale * _dpr)
        ..setFloat(17, g.menuRadius * avgScale * _dpr)
        ..setFloat(18, g.menuVisibility)
        ..setFloat(19, g.sminK * avgScale * _dpr)
        ..setFloat(20, g.rimIntensity)
        ..setFloat(21, _isFastTransitionActive ? 0.0 : g.frostStrength)
        ..setFloat(22, g.ripple)
        ..setFloat(23, g.rimAngleRad)
        ..setFloat(24, g.rimSpread)
        ..setFloat(25, g.accentTint)
        ..setFloat(26, _tone.shaderValue);

      final ui.ImageFilter filter = ui.ImageFilter.shader(activeShader);
      final BackdropFilterLayer backdropLayer =
          (_backdropLayerHandle.layer ?? BackdropFilterLayer())
            ..filter = filter
            ..blendMode = BlendMode.srcOver;
      _backdropLayerHandle.layer = backdropLayer;

      _clipLayerHandle.layer = context.pushClipRect(
        needsCompositing,
        offset,
        Offset.zero & size,
        (PaintingContext innerContext, Offset innerOffset) {
          innerContext.pushLayer(backdropLayer, super.paint, innerOffset);
        },
        clipBehavior: Clip.hardEdge,
        oldLayer: _clipLayerHandle.layer,
      );
      return;
    }

    // Use a translucent vector capsule when shader filters are unavailable.
    _clipLayerHandle.layer = null;
    _backdropLayerHandle.layer = null;
    final Canvas canvas = context.canvas;
    void drawFallbackCapsule(Rect rect, double r) {
      final RRect rrect = RRect.fromRectAndRadius(
        rect.shift(offset).deflate(0.8),
        Radius.circular(r),
      );
      final fill = switch (_tone) {
        LunaGlassTone.ambient => _fallbackFillPaint,
        LunaGlassTone.light => _lightFallbackFillPaint,
        LunaGlassTone.darkOverLight => _darkOverLightFallbackFillPaint,
      };
      canvas.drawRRect(rrect, fill);
      canvas.drawRRect(
        rrect,
        _tone == LunaGlassTone.light
            ? _lightFallbackRimPaint
            : _fallbackRimPaint,
      );
    }

    drawFallbackCapsule(g.barRect, g.barRadius);
    if (g.menuVisibility > 0.01) {
      drawFallbackCapsule(g.menuRect, g.menuRadius);
    }
    super.paint(context, offset);
  }
}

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
    with TickerProviderStateMixin, WidgetsBindingObserver {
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

  ui.FragmentProgram? _program;
  ui.FragmentShader? _shader;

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

    _initShader(LiquidGlassShaderCache.cached);
    if (_program == null) {
      LiquidGlassShaderCache.load().then((ui.FragmentProgram? p) {
        if (mounted && p != null) {
          setState(() => _initShader(p));
        }
      });
    }
  }

  void _initShader(ui.FragmentProgram? program) {
    if (program == null || _program == program) return;
    _program = program;
    _shader?.dispose();
    _shader = program.fragmentShader();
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
    if (!_tickersEnabled || !_isAppActive) {
      _pressController.value = pressed ? 1.0 : 0.0;
      return;
    }
    final double start = _pressController.value.clamp(-0.25, 1.25);
    _pressController.animateWith(
      SpringSimulation(
        pressed ? _pressSpring : _releaseSpring,
        start,
        pressed ? 1.0 : 0.0,
        pressed ? 2.2 : -1.8,
        tolerance: _springTolerance,
      ),
    );
  }

  void _handleTapDown(TapDownDetails details) {
    _touchLocal.value = details.localPosition;
    _animatePress(true);
  }

  void _handleTap() {
    HapticFeedback.selectionClick();
    if (_tickersEnabled && _isAppActive) {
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
    _shader?.dispose();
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
              shader: _shader,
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

/// True refractive iOS-26 Crystal Liquid Glass rounded capsule with live
/// backdrop lensing & optional gentle viscoelastic touch response (`0%` idle).
class LiquidGlassCapsule extends StatefulWidget {
  const LiquidGlassCapsule({
    super.key,
    this.width = 100.0,
    this.height = 44.0,
    this.borderRadius = 22.0,
    this.rimIntensity = 0.68,
    this.bodyAlpha = 0.36,
    this.rimAngleRad = 0.0,
    this.rimSpread = 0.0,
    this.accentTint = 0.0,
    this.interactive = true,
    this.child,
  });

  final double width;
  final double height;
  final double borderRadius;
  final double rimIntensity;
  final double bodyAlpha;
  final double rimAngleRad;
  final double rimSpread;
  final double accentTint;
  final bool interactive;
  final Widget? child;

  @override
  State<LiquidGlassCapsule> createState() => _LiquidGlassCapsuleState();
}

class _LiquidGlassCapsuleState extends State<LiquidGlassCapsule>
    with TickerProviderStateMixin {
  static const SpringDescription _pressSpring = SpringDescription(
    mass: 1.0,
    stiffness: 460.0,
    damping: 28.0,
  );
  static const SpringDescription _releaseSpring = SpringDescription(
    mass: 1.0,
    stiffness: 300.0,
    damping: 17.5,
  );
  static const Tolerance _springTolerance = Tolerance(
    distance: 0.003,
    velocity: 0.015,
  );

  ui.FragmentProgram? _program;
  ui.FragmentShader? _shader;

  late final AnimationController _pressController;
  late final AnimationController _rippleController;
  late final ValueNotifier<Offset> _touchLocal;
  late final Listenable _motionListenable;

  @override
  void initState() {
    super.initState();
    _pressController = AnimationController.unbounded(vsync: this, value: 0.0);
    _rippleController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 520),
    );
    _touchLocal = ValueNotifier<Offset>(
      Offset(widget.width * 0.5 + 4.0, widget.height * 0.5 + 4.0),
    );
    _motionListenable = Listenable.merge(<Listenable>[
      _pressController,
      _rippleController,
      _touchLocal,
    ]);

    _initShader(LiquidGlassShaderCache.cached);
    if (_program == null) {
      LiquidGlassShaderCache.load().then((ui.FragmentProgram? p) {
        if (mounted && p != null) {
          setState(() => _initShader(p));
        }
      });
    }
  }

  void _initShader(ui.FragmentProgram? program) {
    if (program == null || _program == program) return;
    _program = program;
    _shader?.dispose();
    _shader = program.fragmentShader();
  }

  void _animatePress(bool pressed) {
    final double start = _pressController.value.clamp(-0.2, 1.2);
    _pressController.animateWith(
      SpringSimulation(
        pressed ? _pressSpring : _releaseSpring,
        start,
        pressed ? 1.0 : 0.0,
        pressed ? 1.8 : -1.6,
        tolerance: _springTolerance,
      ),
    );
  }

  @override
  void dispose() {
    _pressController.dispose();
    _rippleController.dispose();
    _touchLocal.dispose();
    _shader?.dispose();
    super.dispose();
  }

  LiquidGlassGeometry _resolveGeometry(Size boxSize) {
    final double p = _pressController.value.clamp(-0.2, 1.12);
    final double imp = _rippleController.value;
    final double rippleEnv = (imp > 0.001 && imp < 0.999)
        ? math.sin(imp * math.pi) * math.exp(-imp * 2.4)
        : 0.0;
    final double sx = 1.0 + 0.032 * p;
    final double sy = 1.0 - 0.045 * p;

    final double w = (widget.width * sx).clamp(
      widget.width * 0.88,
      boxSize.width - 1.0,
    );
    final double h = (widget.height * sy).clamp(
      widget.height * 0.88,
      boxSize.height - 1.0,
    );
    final Offset center = Offset(boxSize.width * 0.5, boxSize.height * 0.5);
    final Rect barRect = Rect.fromCenter(center: center, width: w, height: h);
    final double clampedRadius = widget.borderRadius.clamp(
      0.0,
      math.min(w, h) * 0.5,
    );
    return LiquidGlassGeometry(
      barRect: barRect,
      barRadius: clampedRadius,
      touchLocal: _touchLocal.value,
      timeRadians: imp * math.pi * 0.85,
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
    final double dpr = MediaQuery.devicePixelRatioOf(context);
    const double pad = 4.0;

    final Widget glass = LiquidGlassBackdrop(
      shader: _shader,
      dpr: dpr,
      geometryBuilder: _resolveGeometry,
      repaint: _motionListenable,
      child: widget.child == null
          ? const SizedBox.expand()
          : Center(child: widget.child),
    );

    return SizedBox(
      width: widget.width,
      height: widget.height,
      child: OverflowBox(
        minWidth: widget.width + pad * 2.0,
        maxWidth: widget.width + pad * 2.0,
        minHeight: widget.height + pad * 2.0,
        maxHeight: widget.height + pad * 2.0,
        child: widget.interactive
            ? GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTapDown: (TapDownDetails d) {
                  _touchLocal.value = d.localPosition;
                  _animatePress(true);
                },
                onTapUp: (_) {
                  _animatePress(false);
                  _rippleController.forward(from: 0.0);
                },
                onTapCancel: () => _animatePress(false),
                child: glass,
              )
            : glass,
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
  final EdgeInsetsGeometry padding;
  final bool interactive;
  final VoidCallback? onTap;
  final String? semanticsLabel;

  @override
  State<LiquidGlassCard> createState() => _LiquidGlassCardState();
}

class _LiquidGlassCardState extends State<LiquidGlassCard>
    with TickerProviderStateMixin {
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

  ui.FragmentProgram? _program;
  ui.FragmentShader? _shader;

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

    _initShader(LiquidGlassShaderCache.cached);
    if (_program == null) {
      LiquidGlassShaderCache.load().then((ui.FragmentProgram? p) {
        if (mounted && p != null) {
          setState(() => _initShader(p));
        }
      });
    }
  }

  void _initShader(ui.FragmentProgram? program) {
    if (program == null || _program == program) return;
    _program = program;
    _shader?.dispose();
    _shader = program.fragmentShader();
  }

  void _animatePress(bool pressed) {
    final double start = _pressController.value.clamp(-0.18, 1.15);
    _pressController.animateWith(
      SpringSimulation(
        pressed ? _pressSpring : _releaseSpring,
        start,
        pressed ? 1.0 : 0.0,
        pressed ? 1.8 : -1.5,
        tolerance: _springTolerance,
      ),
    );
  }

  @override
  void dispose() {
    _pressController.dispose();
    _rippleController.dispose();
    _touchLocal.dispose();
    _shader?.dispose();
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
    );
  }

  @override
  Widget build(BuildContext context) {
    final double dpr = MediaQuery.devicePixelRatioOf(context);
    final bool isInteractive = widget.interactive || widget.onTap != null;

    Widget content = LiquidGlassBackdrop(
      shader: _shader,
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
          if ((scale - 1.0).abs() < 0.0005) return child!;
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
          _rippleController.forward(from: 0.0);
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
