import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';

import 'package:luna/theme/luna_theme.dart';
import 'package:luna/theme/luna_prism.dart' as prism;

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

/// Owns the per-widget shader instance while sharing the compiled program.
/// In `standard` (Material You) surface mode, skips shader allocation entirely
/// to guarantee zero shader overhead.
mixin LiquidGlassShaderState<T extends StatefulWidget> on State<T> {
  ui.FragmentShader? _glassShader;
  bool _shaderEnabled = false;
  bool _shaderLoading = false;

  @protected
  ui.FragmentShader? get glassShader => _shaderEnabled ? _glassShader : null;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final bool enabled =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.liquidGlass;
    if (enabled == _shaderEnabled) return;
    _shaderEnabled = enabled;
    if (!enabled) {
      _glassShader?.dispose();
      _glassShader = null;
      return;
    }
    final cached = LiquidGlassShaderCache.cached;
    if (cached != null) {
      _glassShader = cached.fragmentShader();
      return;
    }
    if (_shaderLoading) return;
    _shaderLoading = true;
    LiquidGlassShaderCache.load().then((program) {
      _shaderLoading = false;
      if (mounted && _shaderEnabled && program != null) {
        setState(() => _glassShader = program.fragmentShader());
      }
    });
  }

  @override
  void dispose() {
    _glassShader?.dispose();
    super.dispose();
  }
}

/// Distinct tactile liquid micro-motion personalities for circular glass buttons.
enum LiquidButtonMotion {
  /// Gentle viscoelastic droplet squish & elastic release (sidebar trigger).
  dropletSquish,

  /// Playful anisotropic jelly squish + brief pen-dip tilt (new chat).
  composeJelly,
}

enum LiquidGlassOverlayStyle { none, frosted, clear }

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
    this.overlayStyle = LiquidGlassOverlayStyle.none,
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
  final LiquidGlassOverlayStyle overlayStyle;

  @override
  bool operator ==(Object other) {
    if (identical(this, other)) return true;
    return other is LiquidGlassGeometry &&
        other.barRect == barRect &&
        other.barRadius == barRadius &&
        other.menuRect == menuRect &&
        other.menuRadius == menuRadius &&
        other.menuVisibility == menuVisibility &&
        other.sminK == sminK &&
        other.touchLocal == touchLocal &&
        other.timeRadians == timeRadians &&
        other.press == press &&
        other.focus == focus &&
        other.ripple == ripple &&
        other.rimIntensity == rimIntensity &&
        other.frostStrength == frostStrength &&
        other.rimAngleRad == rimAngleRad &&
        other.rimSpread == rimSpread &&
        other.accentTint == accentTint &&
        other.overlayStyle == overlayStyle;
  }

  @override
  int get hashCode => Object.hash(
    barRect,
    barRadius,
    menuRect,
    menuRadius,
    menuVisibility,
    sminK,
    touchLocal,
    timeRadians,
    press,
    focus,
    ripple,
    rimIntensity,
    frostStrength,
    rimAngleRad,
    rimSpread,
    accentTint,
    overlayStyle,
  );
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

  List<Listenable> _ancestorRepaintsOf(BuildContext context) {
    final List<Listenable> repaints = LiquidGlassTransformScope.allOf(context);
    final ScrollPosition? position = Scrollable.maybeOf(context)?.position;
    if (position != null && !repaints.contains(position)) {
      repaints.add(position);
    }
    return repaints;
  }

  @override
  RenderLiquidGlassBackdrop createRenderObject(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final ({Color fill, Color border})? tonal = isStandard
        ? _resolveTonalColors(context)
        : null;
    return RenderLiquidGlassBackdrop(
      shader: isStandard ? null : shader,
      dpr: dpr,
      geometryBuilder: geometryBuilder,
      repaint: repaint,
      tone: LunaBackdropStyle.glassToneOf(context),
      tonalFill: tonal?.fill,
      tonalBorder: tonal?.border,
      ancestorRepaints: _ancestorRepaintsOf(context),
      fastPredicates: LiquidGlassTransformScope.fastPredicatesOf(context),
    );
  }

  @override
  void updateRenderObject(
    BuildContext context,
    covariant RenderLiquidGlassBackdrop renderObject,
  ) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final ({Color fill, Color border})? tonal = isStandard
        ? _resolveTonalColors(context)
        : null;
    renderObject
      ..shader = isStandard ? null : shader
      ..dpr = dpr
      ..geometryBuilder = geometryBuilder
      ..repaint = repaint
      ..tone = LunaBackdropStyle.glassToneOf(context)
      ..tonalFill = tonal?.fill
      ..tonalBorder = tonal?.border
      ..ancestorRepaints = _ancestorRepaintsOf(context)
      ..fastPredicates = LiquidGlassTransformScope.fastPredicatesOf(context);
  }

  static ({Color fill, Color border}) _resolveTonalColors(
    BuildContext context,
  ) {
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final bool overWallpaper = LunaBackdropStyle.hasWallpaperOf(context);
    final Color base = prism.SurfaceLevel.floatingOf(scheme).colorOf(scheme);
    final bool dark = scheme.brightness == Brightness.dark;
    return (
      fill: overWallpaper ? base.withValues(alpha: dark ? 0.86 : 0.90) : base,
      border: scheme.outlineVariant.withValues(alpha: dark ? 0.34 : 0.26),
    );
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
    Color? tonalFill,
    Color? tonalBorder,
    List<Listenable> ancestorRepaints = const <Listenable>[],
    List<bool Function()> fastPredicates = const <bool Function()>[],
  }) {
    _shader = shader;
    _dpr = dpr;
    _geometryBuilder = geometryBuilder;
    _repaint = repaint;
    _tone = tone;
    _tonalFill = tonalFill;
    _tonalBorder = tonalBorder;
    _ancestorRepaints = ancestorRepaints;
    _fastPredicates = fastPredicates;
  }

  static final Paint _fallbackFillPaint = Paint()
    ..color = const Color(0x40121216);
  static final Paint _lightFallbackFillPaint = Paint()
    ..color = const Color(0xA3FFFFFF);
  static final Paint _darkOverLightFallbackFillPaint = Paint()
    ..color = const Color(0xDE171920);
  static final Paint _clearOverlayFallbackFillPaint = Paint()
    ..color = LunaColors.pureBlack.withValues(alpha: .56);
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
  ui.FragmentShader? _lastShader;
  ui.ImageFilter? _cachedFilter;
  final Float64List _lastUniforms = Float64List.fromList(
    List<double>.filled(_uniformCount, double.nan),
  );
  static const int _uniformCount = 45;

  set shader(ui.FragmentShader? value) {
    if (_shader == value) return;
    _shader = value;
    _cachedFilter = null;
    markNeedsPaint();
  }

  late LunaGlassTone _tone;
  set tone(LunaGlassTone value) {
    if (_tone == value) return;
    _tone = value;
    markNeedsPaint();
  }

  Color? _tonalFill;
  set tonalFill(Color? value) {
    if (_tonalFill == value) return;
    _tonalFill = value;
    markNeedsPaint();
  }

  Color? _tonalBorder;
  set tonalBorder(Color? value) {
    if (_tonalBorder == value) return;
    _tonalBorder = value;
    markNeedsPaint();
  }

  late double _dpr;
  set dpr(double value) {
    if (_dpr == value) return;
    _dpr = value;
    markNeedsPaint();
  }

  LiquidGlassGeometry? _lastGeometry;
  late LiquidGlassGeometryBuilder _geometryBuilder;
  set geometryBuilder(LiquidGlassGeometryBuilder value) {
    if (identical(_geometryBuilder, value)) return;
    _geometryBuilder = value;
    if (hasSize && _lastGeometry != null) {
      if (value(size) == _lastGeometry) return;
    }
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
    if (listEquals(_fastPredicates, value)) return;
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
    _cachedFilter = null;
    _lastShader = null;
    _clipLayerHandle.layer = null;
    _backdropLayerHandle.layer = null;
    super.dispose();
  }

  final Float64List _pendingUniforms = Float64List(_uniformCount);

  (ui.ImageFilter, bool) _resolveShaderFilter(
    ui.FragmentShader shader,
    LiquidGlassGeometry g,
  ) {
    final Matrix4 transform = getTransformTo(null);
    final Offset origin = MatrixUtils.transformPoint(transform, Offset.zero);
    final Offset dxVec =
        MatrixUtils.transformPoint(transform, const Offset(1.0, 0.0)) - origin;
    final Offset dyVec =
        MatrixUtils.transformPoint(transform, const Offset(0.0, 1.0)) - origin;
    final double scaleX = dxVec.distance > 0.001 ? dxVec.distance : 1.0;
    final double scaleY = dyVec.distance > 0.001 ? dyVec.distance : 1.0;
    final double avgScale = (scaleX + scaleY) * 0.5;
    final double dpr = math.max(_dpr * avgScale, 1.0);
    final double invDpr = 1.0 / dpr;

    Offset toPhys(Offset local) {
      final Offset global = MatrixUtils.transformPoint(transform, local);
      return Offset(global.dx * _dpr, global.dy * _dpr);
    }

    final Offset barCenterPx = toPhys(g.barRect.center);
    final double barHalfX = math.max(
      g.barRect.width * 0.5 * scaleX * _dpr - 0.5 * dpr,
      1.0,
    );
    final double barHalfY = math.max(
      g.barRect.height * 0.5 * scaleY * _dpr - 0.5 * dpr,
      1.0,
    );
    final double barR = math.min(
      g.barRadius * avgScale * _dpr,
      math.min(barHalfX, barHalfY),
    );

    final Offset menuCenterPx = toPhys(g.menuRect.center);
    final double menuHalfX = math.max(
      g.menuRect.width * 0.5 * scaleX * _dpr - 0.5 * dpr,
      1.0,
    );
    final double menuHalfY = math.max(
      g.menuRect.height * 0.5 * scaleY * _dpr - 0.5 * dpr,
      1.0,
    );
    final double menuR = math.min(
      g.menuRadius * avgScale * _dpr,
      math.min(menuHalfX, menuHalfY),
    );

    final Offset touchPx = toPhys(g.touchLocal ?? g.barRect.center);

    final bool hasMenu = g.menuVisibility > 0.001;
    final double sminKPx = g.sminK * avgScale * _dpr;
    final bool hasNeck = hasMenu && sminKPx > 0.4 * dpr;
    final double neckNorm = hasNeck
        ? (sminKPx / (22.0 * dpr)).clamp(0.0, 1.0)
        : 0.0;

    final double rimStrength = g.rimIntensity.clamp(0.0, 1.0);
    final double frostStrength =
        (_isFastTransitionActive ? 0.0 : g.frostStrength).clamp(0.0, 1.0);
    final double frostMixPx =
        (1.4 + (3.2 - 1.4) * frostStrength) *
        (g.overlayStyle == LiquidGlassOverlayStyle.frosted ? 1.8 : 1.0) *
        dpr;
    final double glassTintAlpha =
        ((0.18 + (0.28 - 0.18) * frostStrength) + 0.020 * g.focus * rimStrength)
            .clamp(0.0, 0.82);
    final double lightFrostTint = 0.20 + 0.15 * frostStrength;

    final double bezelRefractBaseDp = 8.5 + 2.8 * rimStrength;
    final double coreDomingDp = 2.0 + 0.7 * rimStrength;
    final double rimScale = 0.52 + 0.48 * rimStrength;
    final double baseRim = 0.015 + 0.022 * g.focus;
    final double rimBrightness = 0.88 + 0.14 * g.focus;

    final double lightAngle = g.rimAngleRad;
    final double cosL = math.cos(lightAngle);
    final double sinL = math.sin(lightAngle);
    const double baseKx = -0.66;
    const double baseKy = -0.75;
    final double keyX = baseKx * cosL - baseKy * sinL;
    final double keyY = baseKx * sinL + baseKy * cosL;

    final double bounceAngle = lightAngle * 0.72;
    final double cosB = math.cos(bounceAngle);
    final double sinB = math.sin(bounceAngle);
    const double baseBx = 0.66;
    const double baseBy = 0.75;
    final double bounceX = baseBx * cosB - baseBy * sinB;
    final double bounceY = baseBx * sinB + baseBy * cosB;

    final double lightSpread = g.rimSpread.clamp(-1.0, 1.0);
    final double keyPowBroad = (4.2 - lightSpread * 0.9).clamp(2.8, 6.0);
    final double keyPowSharp = (14.0 - lightSpread * 3.0).clamp(9.0, 20.0);
    final double bouncePowBroad = (4.8 - lightSpread * 0.8).clamp(3.2, 6.8);
    final double glintPhaseBias = 1.05 - lightAngle * 0.85 - g.timeRadians;

    final double pressGain = 5.2 * g.press;
    final double rippleGain = 2.6 * g.ripple;
    final double touchSpecGain =
        (0.55 * g.press + 0.06 * g.focus) * math.max(rimStrength, 0.45);
    final double touchActiveFlag =
        (g.press > 0.001 || g.ripple > 0.001 || g.focus > 0.001) ? 1.0 : 0.0;
    final double focusActiveFlag = g.focus > 0.001 ? 1.0 : 0.0;

    final Float64List next = _pendingUniforms;
    next[0] = 0.0;
    next[1] = 0.0;
    next[2] = dpr;
    next[3] = invDpr;
    next[4] = touchPx.dx;
    next[5] = touchPx.dy;
    next[6] = barCenterPx.dx;
    next[7] = barCenterPx.dy;
    next[8] = barHalfX;
    next[9] = barHalfY;
    next[10] = menuCenterPx.dx;
    next[11] = menuCenterPx.dy;
    next[12] = menuHalfX;
    next[13] = menuHalfY;
    next[14] = barR;
    next[15] = menuR;
    next[16] = g.menuVisibility;
    next[17] = sminKPx;
    next[18] = neckNorm;
    next[19] = hasNeck ? 1.0 : 0.0;
    next[20] = pressGain;
    next[21] = rippleGain;
    next[22] = touchSpecGain;
    next[23] = touchActiveFlag;
    next[24] = frostStrength;
    next[25] = frostMixPx;
    next[26] = glassTintAlpha;
    next[27] = lightFrostTint;
    next[28] = bezelRefractBaseDp;
    next[29] = coreDomingDp;
    next[30] = rimScale;
    next[31] = baseRim;
    next[32] = keyX;
    next[33] = keyY;
    next[34] = bounceX;
    next[35] = bounceY;
    next[36] = keyPowBroad;
    next[37] = keyPowSharp;
    next[38] = bouncePowBroad;
    next[39] = glintPhaseBias;
    next[40] = rimBrightness;
    next[41] = g.timeRadians * 5.2;
    next[42] = _tone.shaderValue;
    next[43] = focusActiveFlag;
    next[44] = g.overlayStyle.index.toDouble();

    bool unchanged = identical(shader, _lastShader) && _cachedFilter != null;
    if (unchanged) {
      for (int i = 0; i < _uniformCount; i++) {
        if (next[i] != _lastUniforms[i]) {
          unchanged = false;
          break;
        }
      }
    }
    if (unchanged) {
      return (_cachedFilter!, true);
    }

    for (int i = 0; i < _uniformCount; i++) {
      final double v = next[i];
      _lastUniforms[i] = v;
      shader.setFloat(i, v);
    }
    _lastShader = shader;
    final ui.ImageFilter filter = ui.ImageFilter.shader(shader);
    _cachedFilter = filter;
    return (filter, false);
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    if (size.isEmpty) {
      super.paint(context, offset);
      return;
    }

    final LiquidGlassGeometry g = _geometryBuilder(size);
    _lastGeometry = g;
    final ui.FragmentShader? activeShader = _shader;

    if (activeShader != null && ui.ImageFilter.isShaderFilterSupported) {
      final (ui.ImageFilter filter, bool unchanged) = _resolveShaderFilter(
        activeShader,
        g,
      );
      // Filters backed by the same shader compare equal even when its uniforms
      // move. A new layer forces the updated uniforms into the scene.
      if (!unchanged || _backdropLayerHandle.layer == null) {
        _backdropLayerHandle.layer = BackdropFilterLayer(
          filter: filter,
          blendMode: BlendMode.srcOver,
        );
      }
      final BackdropFilterLayer backdropLayer = _backdropLayerHandle.layer!;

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
      final Color? tonalFill = _tonalFill;
      if (tonalFill != null) {
        final Color resolvedFill = g.overlayStyle == LiquidGlassOverlayStyle.clear
            ? LunaColors.pureBlack.withValues(alpha: .56)
            : tonalFill;
        canvas.drawRRect(rrect, Paint()..color = resolvedFill);
        final Color? tonalBorder = _tonalBorder;
        if (tonalBorder != null) {
          canvas.drawRRect(
            rrect,
            Paint()
              ..style = PaintingStyle.stroke
              ..strokeWidth = 0.75
              ..color = tonalBorder,
          );
        }
        return;
      }
      final fill = switch ((_tone, g.overlayStyle)) {
        (LunaGlassTone.light, _) => _lightFallbackFillPaint,
        (_, LiquidGlassOverlayStyle.clear) => _clearOverlayFallbackFillPaint,
        (LunaGlassTone.ambient, LiquidGlassOverlayStyle.none) =>
          _fallbackFillPaint,
        _ => _darkOverLightFallbackFillPaint,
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
      final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
      final bool overWallpaper = LunaBackdropStyle.hasWallpaperOf(context);
      final Color base = prism.SurfaceLevel.floatingOf(scheme).colorOf(scheme);
      final Color fill = overWallpaper
          ? base.withValues(
              alpha: scheme.brightness == Brightness.dark ? 0.84 : 0.90,
            )
          : base;
      final BorderSide side = overWallpaper
          ? BorderSide(
              color: scheme.outlineVariant.withValues(
                alpha: scheme.brightness == Brightness.dark ? 0.34 : 0.28,
              ),
              width: 0.65,
            )
          : BorderSide.none;
      return Semantics(
        button: true,
        label: widget.semanticsLabel,
        child: SizedBox(
          width: widget.size,
          height: widget.size,
          child: DecoratedBox(
            decoration: ShapeDecoration(
              shape: const CircleBorder(),
              shadows: <BoxShadow>[
                BoxShadow(
                  color: scheme.shadow.withValues(
                    alpha: scheme.brightness == Brightness.dark ? 0.24 : 0.08,
                  ),
                  blurRadius: 10,
                  offset: const Offset(0, 3),
                ),
              ],
            ),
            child: prism.PressSurface(
              fill: fill,
              shape: const CircleBorder(),
              side: side,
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
