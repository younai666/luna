import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';

import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';

/// Applies Luna's GPU separable progressive blur + adaptive edge dissolve
/// (`shaders/soft_scroll_edge.frag`) to both the top header zone and bottom
/// floating dock zone of scrollable screens.
///
/// - On solid backdrops (OLED black, warm ivory light, or any custom color):
///   runs the exact 2-pass `ImageFilter.shader` progressive blur + color-matched
///   fade used in [LunaChatFeed], falling back to smooth cubic scrims on Skia.
/// - On custom wallpaper backdrops: uses an 8-stop cubic `ShaderMask(dstIn)`
///   alpha dissolve so scrolling content melts cleanly into the wallpaper.
class LunaSoftScrollEdges extends StatefulWidget {
  const LunaSoftScrollEdges({
    super.key,
    required this.topCrispOffset,
    required this.bottomBarHeight,
    required this.bottomBarMargin,
    this.hasWallpaper = false,
    required this.child,
  });

  /// Distance below `MediaQuery.paddingOf(context).top` where content becomes
  /// 100% sharp (e.g. `86.0` for the Luna home header).
  final double topCrispOffset;

  /// Height of the bottom floating bar (e.g. `LunaFloatingNavigationDock.barHeight`).
  final double bottomBarHeight;

  /// Distance from screen bottom to the bottom edge of the floating bar
  /// (including safe bottom padding).
  final double bottomBarMargin;

  /// True when a custom wallpaper image is active behind the scroll view.
  final bool hasWallpaper;

  final Widget child;

  @override
  State<LunaSoftScrollEdges> createState() => _LunaSoftScrollEdgesState();
}

typedef _EdgeKey = ({
  double height,
  double safeTop,
  double topCrisp,
  double barTop,
  double barBottom,
  Color canvas,
});

class _LunaSoftScrollEdgesState extends State<LunaSoftScrollEdges> {
  static const int _rampSamples = 8;
  static const double _bottomLeadDp = 36.0;

  ui.FragmentProgram? _program;
  ui.FragmentShader? _hShader;
  ui.FragmentShader? _vShader;
  _EdgeKey? _cachedKey;
  (ui.ImageFilter, ui.ImageFilter)? _cachedFilters;

  @override
  void initState() {
    super.initState();
    _initShader(LiquidGlassShaderCache.softEdgeCached);
    if (_program == null) {
      LiquidGlassShaderCache.loadSoftEdge().then((ui.FragmentProgram? p) {
        if (mounted && p != null) {
          setState(() => _initShader(p));
        }
      });
    }
  }

  void _initShader(ui.FragmentProgram? program) {
    if (program == null || _program == program) return;
    _program = program;
    _cachedKey = null;
    _cachedFilters = null;
    _hShader?.dispose();
    _vShader?.dispose();
    _hShader = program.fragmentShader();
    _vShader = program.fragmentShader();
  }

  @override
  void dispose() {
    _hShader?.dispose();
    _vShader?.dispose();
    super.dispose();
  }

  (ui.ImageFilter, ui.ImageFilter) _configureFilters(_EdgeKey key) {
    final double h = key.height;
    final double invH = 1.0 / h;
    final double topCrisp = key.topCrisp.clamp(key.safeTop + 12.0, h * 0.45);
    final double botCrisp = (key.barTop - _bottomLeadDp).clamp(
      topCrisp + 1.0,
      h - 1.0,
    );
    final double legacyBotCrisp = (key.barTop - 48.0).clamp(
      topCrisp + 1.0,
      h - 1.0,
    );

    ui.ImageFilter pass(ui.FragmentShader shader, double axisX, double axisY) {
      shader
        ..setFloat(2, h)
        ..setFloat(3, key.safeTop * invH)
        ..setFloat(4, topCrisp * invH)
        ..setFloat(5, botCrisp * invH)
        ..setFloat(6, key.barTop * invH)
        ..setFloat(7, key.barBottom * invH)
        ..setFloat(8, axisX)
        ..setFloat(9, axisY)
        ..setFloat(10, axisY)
        ..setFloat(11, legacyBotCrisp * invH)
        ..setFloat(12, key.canvas.r)
        ..setFloat(13, key.canvas.g)
        ..setFloat(14, key.canvas.b);
      return ui.ImageFilter.shader(shader);
    }

    return (pass(_hShader!, 1.0, 0.0), pass(_vShader!, 0.0, 1.0));
  }

  ui.Shader _buildWallpaperDissolveShader({
    required Rect bounds,
    required double safeTop,
    required double topCrisp,
    required double barTop,
  }) {
    final double h = bounds.height;
    if (h <= 1.0) {
      return const LinearGradient(
        colors: <Color>[Colors.white, Colors.white],
      ).createShader(bounds);
    }
    final double topZeroY = (safeTop + 26.0).clamp(0.0, h * 0.40);
    final double topFullY = topCrisp.clamp(topZeroY + 1.0, h * 0.46);
    final double botFullY = (barTop - _bottomLeadDp).clamp(
      topFullY + 1.0,
      h - 1.0,
    );
    final double botZeroY = (barTop + 8.0).clamp(botFullY + 1.0, h);

    final List<Color> colors = <Color>[];
    final List<double> stops = <double>[];
    void addStop(double y, double alpha) {
      stops.add((y / h).clamp(0.0, 1.0));
      colors.add(Colors.white.withValues(alpha: alpha));
    }

    addStop(0.0, 0.0);
    addStop(topZeroY, 0.0);
    for (int i = 1; i < _rampSamples; i++) {
      final double t = i / _rampSamples;
      final double eased = t * t * (3.0 - 2.0 * t);
      addStop(ui.lerpDouble(topZeroY, topFullY, t)!, eased);
    }
    addStop(topFullY, 1.0);
    addStop(botFullY, 1.0);
    for (int i = 1; i < _rampSamples; i++) {
      final double t = i / _rampSamples;
      final double eased = 1.0 - t * t * (3.0 - 2.0 * t);
      addStop(ui.lerpDouble(botFullY, botZeroY, t)!, eased);
    }
    addStop(botZeroY, 0.0);
    addStop(h, 0.0);

    return LinearGradient(
      begin: Alignment.topCenter,
      end: Alignment.bottomCenter,
      colors: colors,
      stops: stops,
      tileMode: ui.TileMode.clamp,
    ).createShader(bounds);
  }

  Widget _buildSolidFallback({
    required double height,
    required double safeTop,
    required double topCrisp,
    required double barTop,
    required Color canvas,
  }) {
    if (height < 25.0) return widget.child;
    final double topZeroY = (safeTop + 24.0).clamp(0.0, height * 0.40);
    final double topFullY = topCrisp.clamp(topZeroY + 1.0, height * 0.46);
    final double botFullY = (barTop - _bottomLeadDp).clamp(
      topFullY + 1.0,
      height - 1.0,
    );
    final double botZeroY = (barTop + 8.0).clamp(botFullY + 1.0, height);
    final double botSpan = height - botFullY;

    final List<Color> topColors = <Color>[canvas, canvas];
    final List<double> topStops = <double>[0.0, topZeroY / topFullY];
    for (int i = 1; i < _rampSamples; i++) {
      final double t = i / _rampSamples;
      final double eased = 1.0 - t * t * (3.0 - 2.0 * t);
      topStops.add(ui.lerpDouble(topZeroY, topFullY, t)! / topFullY);
      topColors.add(canvas.withValues(alpha: eased));
    }
    topStops.add(1.0);
    topColors.add(canvas.withValues(alpha: 0.0));

    final List<Color> botColors = <Color>[canvas.withValues(alpha: 0.0)];
    final List<double> botStops = <double>[0.0];
    for (int i = 1; i < _rampSamples; i++) {
      final double t = i / _rampSamples;
      final double eased = t * t * (3.0 - 2.0 * t);
      botStops.add((ui.lerpDouble(botFullY, botZeroY, t)! - botFullY) / botSpan);
      botColors.add(canvas.withValues(alpha: eased));
    }
    botStops.add((botZeroY - botFullY) / botSpan);
    botColors.add(canvas);
    botStops.add(1.0);
    botColors.add(canvas);

    return Stack(
      fit: StackFit.expand,
      children: <Widget>[
        widget.child,
        Positioned(
          top: 0.0,
          left: 0.0,
          right: 0.0,
          height: topFullY,
          child: IgnorePointer(
            child: DecoratedBox(
              decoration: BoxDecoration(
                gradient: LinearGradient(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: topColors,
                  stops: topStops,
                ),
              ),
            ),
          ),
        ),
        Positioned(
          top: botFullY,
          left: 0.0,
          right: 0.0,
          height: botSpan,
          child: IgnorePointer(
            child: DecoratedBox(
              decoration: BoxDecoration(
                gradient: LinearGradient(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: botColors,
                  stops: botStops,
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final double safeTop = MediaQuery.paddingOf(context).top;
    final Color canvas =
        LunaBackdropStyle.solidColorOf(context) ?? LunaColors.pureBlack;

    return LayoutBuilder(
      builder: (context, constraints) {
        final double h = constraints.maxHeight;
        if (!h.isFinite || h < 48.0) return widget.child;

        final double topCrisp = (safeTop + widget.topCrispOffset).clamp(
          safeTop + 16.0,
          h * 0.45,
        );
        final double barTop =
            (h - widget.bottomBarMargin - widget.bottomBarHeight).clamp(
              topCrisp + 2.0,
              h,
            );
        final double barBottom = (barTop + widget.bottomBarHeight).clamp(
          barTop + 1.0,
          h,
        );

        if (!widget.hasWallpaper &&
            _hShader != null &&
            _vShader != null &&
            ui.ImageFilter.isShaderFilterSupported &&
            h * 0.45 >= safeTop + 12.0) {
          final _EdgeKey key = (
            height: h,
            safeTop: safeTop,
            topCrisp: topCrisp,
            barTop: barTop,
            barBottom: barBottom,
            canvas: canvas,
          );
          if (_cachedKey != key) {
            _cachedFilters = _configureFilters(key);
            _cachedKey = key;
          }
          final (horizontal, vertical) = _cachedFilters!;
          final double headerFadeHeight = (safeTop + 74.0).clamp(
            safeTop + 32.0,
            h * 0.35,
          );
          return Stack(
            fit: StackFit.expand,
            children: <Widget>[
              LunaSoftEdgePass(
                filter: vertical,
                child: LunaSoftEdgePass(
                  filter: horizontal,
                  child: ColoredBox(color: canvas, child: widget.child),
                ),
              ),
              Positioned(
                top: 0.0,
                left: 0.0,
                right: 0.0,
                height: headerFadeHeight,
                child: IgnorePointer(
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      gradient: LinearGradient(
                        begin: Alignment.topCenter,
                        end: Alignment.bottomCenter,
                        colors: <Color>[
                          canvas.withValues(alpha: 0.94),
                          canvas.withValues(alpha: 0.82),
                          canvas.withValues(alpha: 0.56),
                          canvas.withValues(alpha: 0.22),
                          canvas.withValues(alpha: 0.0),
                        ],
                        stops: const <double>[0.0, 0.36, 0.62, 0.84, 1.0],
                      ),
                    ),
                  ),
                ),
              ),
            ],
          );
        }

        if (widget.hasWallpaper) {
          return ShaderMask(
            blendMode: BlendMode.dstIn,
            shaderCallback: (bounds) => _buildWallpaperDissolveShader(
              bounds: bounds,
              safeTop: safeTop,
              topCrisp: topCrisp,
              barTop: barTop,
            ),
            child: widget.child,
          );
        }

        return _buildSolidFallback(
          height: h,
          safeTop: safeTop,
          topCrisp: topCrisp,
          barTop: barTop,
          canvas: canvas,
        );
      },
    );
  }
}

class LunaSoftEdgePass extends SingleChildRenderObjectWidget {
  const LunaSoftEdgePass({super.key, required this.filter, required super.child});

  final ui.ImageFilter filter;

  @override
  RenderLunaSoftEdgePass createRenderObject(BuildContext context) =>
      RenderLunaSoftEdgePass(filter);

  @override
  void updateRenderObject(
    BuildContext context,
    RenderLunaSoftEdgePass renderObject,
  ) {
    renderObject.filter = filter;
  }
}

class RenderLunaSoftEdgePass extends RenderProxyBox {
  RenderLunaSoftEdgePass(this._filter);

  ui.ImageFilter _filter;

  set filter(ui.ImageFilter value) {
    if (identical(value, _filter)) return;
    _filter = value;
    markNeedsCompositedLayerUpdate();
  }

  @override
  bool get alwaysNeedsCompositing => child != null;

  @override
  bool get isRepaintBoundary => alwaysNeedsCompositing;

  @override
  OffsetLayer updateCompositedLayer({
    required covariant LunaSoftEdgeLayer? oldLayer,
  }) {
    return (oldLayer ?? LunaSoftEdgeLayer())..filter = _filter;
  }
}

class LunaSoftEdgeLayer extends ImageFilterLayer {
  ui.ImageFilter? _filter;

  @override
  ui.ImageFilter? get imageFilter => _filter;

  set filter(ui.ImageFilter value) {
    if (identical(value, _filter)) return;
    _filter = value;
    // Shader filter equality only compares shader identity. An updated filter
    // snapshots new uniforms and must produce a fresh engine layer.
    engineLayer = null;
    markNeedsAddToScene();
  }
}
