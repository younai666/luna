import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';

import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';

/// Shared scroll fades for the navigation dock and chat composer. Only solid
/// Liquid Glass pages use the two-pass blur; wallpapers use an alpha mask.
class LunaSoftScrollEdges extends StatefulWidget {
  const LunaSoftScrollEdges({
    super.key,
    required this.topCrispOffset,
    required this.bottomBarHeight,
    required this.bottomBarMargin,
    this.hasWallpaper = false,
    required this.child,
  }) : _chatCanvas = null;

  const LunaSoftScrollEdges.chat({
    super.key,
    required Color canvas,
    required this.bottomBarHeight,
    required this.bottomBarMargin,
    required this.hasWallpaper,
    required this.child,
  }) : _chatCanvas = canvas,
       topCrispOffset = 100.0;

  final Color? _chatCanvas;
  bool get _isChat => _chatCanvas != null;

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
  bool isChat,
});

typedef _FadeBounds = ({
  double topZero,
  double topFull,
  double bottomFull,
  double bottomZero,
});

class _LunaSoftScrollEdgesState extends State<LunaSoftScrollEdges> {
  static const int _rampSamples = 8;
  static const double _bottomLeadDp = 36.0;

  ui.FragmentProgram? _program;
  ui.FragmentShader? _hShader;
  ui.FragmentShader? _vShader;
  _EdgeKey? _cachedKey;
  (ui.ImageFilter, ui.ImageFilter)? _cachedFilters;

  (_FadeBounds, double, Color)? _scrimKey;
  List<Widget> _solidScrims = const [];

  bool _shaderEnabled = false;
  bool _shaderLoading = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final bool enabled =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.liquidGlass;
    if (enabled == _shaderEnabled) return;
    _shaderEnabled = enabled;
    if (!enabled) {
      _hShader?.dispose();
      _vShader?.dispose();
      _hShader = null;
      _vShader = null;
      _program = null;
      _cachedKey = null;
      _cachedFilters = null;
      return;
    }
    _initShader(LiquidGlassShaderCache.softEdgeCached);
    if (_program == null && !_shaderLoading) {
      _shaderLoading = true;
      LiquidGlassShaderCache.loadSoftEdge().then((ui.FragmentProgram? p) {
        _shaderLoading = false;
        if (mounted && _shaderEnabled && p != null) {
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
    final double legacyBotCrisp = (key.barTop - (key.isChat ? 52.0 : 48.0))
        .clamp(topCrisp + 1.0, h - 1.0);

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

  // The composer and floating dock intentionally have different clearances.
  _FadeBounds _fadeBounds(
    double h,
    double safeTop,
    double topCrisp,
    double barTop,
  ) {
    final chat = widget._isChat;
    final topInset = chat ? 52.0 : (widget.hasWallpaper ? 26.0 : 24.0);
    final topZero = (safeTop + topInset).clamp(0.0, h * (chat ? 0.44 : 0.40));
    final topFull = (chat ? safeTop + 104.0 : topCrisp).clamp(
      topZero + 1.0,
      h * (chat ? 0.48 : 0.46),
    );
    final bottomFull = (barTop - (chat ? 30.0 : _bottomLeadDp)).clamp(
      topFull + 1.0,
      h - 1.0,
    );
    final bottomZero = (barTop + (chat ? 4.0 : 8.0)).clamp(bottomFull + 1.0, h);
    return (
      topZero: topZero,
      topFull: topFull,
      bottomFull: bottomFull,
      bottomZero: bottomZero,
    );
  }

  ui.Shader _buildWallpaperDissolveShader({
    required Rect bounds,
    required double safeTop,
    required double topCrisp,
    required double barTop,
  }) {
    final double h = bounds.height;
    if (h < 25.0) {
      return const LinearGradient(colors: <Color>[Colors.white, Colors.white])
          .createShader(bounds);
    }
    final fade = _fadeBounds(h, safeTop, topCrisp, barTop);
    final List<Color> colors = <Color>[];
    final List<double> stops = <double>[];
    void addStop(double y, double alpha) {
      stops.add((y / h).clamp(0.0, 1.0));
      colors.add(Colors.white.withValues(alpha: alpha));
    }

    addStop(0.0, 0.0);
    addStop(fade.topZero, 0.0);
    for (int i = 1; i < _rampSamples; i++) {
      final double t = i / _rampSamples;
      final double eased = t * t * (3.0 - 2.0 * t);
      addStop(ui.lerpDouble(fade.topZero, fade.topFull, t)!, eased);
    }
    addStop(fade.topFull, 1.0);
    addStop(fade.bottomFull, 1.0);
    for (int i = 1; i < _rampSamples; i++) {
      final double t = i / _rampSamples;
      final double eased = 1.0 - t * t * (3.0 - 2.0 * t);
      addStop(ui.lerpDouble(fade.bottomFull, fade.bottomZero, t)!, eased);
    }
    addStop(fade.bottomZero, 0.0);
    addStop(h, 0.0);

    return LinearGradient(
      begin: Alignment.topCenter,
      end: Alignment.bottomCenter,
      colors: colors,
      stops: stops,
      tileMode: ui.TileMode.clamp,
    ).createShader(bounds);
  }

  List<Widget> _buildSolidScrims(
    _FadeBounds fade,
    double height,
    Color canvas,
  ) {
    final bottomHeight = height - fade.bottomFull;
    final topColors = [canvas, canvas];
    final topStops = [0.0, fade.topZero / fade.topFull];
    final bottomColors = [canvas.withValues(alpha: 0.0)];
    final bottomStops = [0.0];
    for (int i = 1; i < _rampSamples; i++) {
      final t = i / _rampSamples;
      final eased = t * t * (3.0 - 2.0 * t);
      final top = ui.lerpDouble(fade.topZero, fade.topFull, t)!;
      final bottom = ui.lerpDouble(fade.bottomFull, fade.bottomZero, t)!;
      topStops.add(top / fade.topFull);
      topColors.add(canvas.withValues(alpha: 1.0 - eased));
      bottomStops.add((bottom - fade.bottomFull) / bottomHeight);
      bottomColors.add(canvas.withValues(alpha: eased));
    }
    topStops.add(1.0);
    topColors.add(canvas.withValues(alpha: 0.0));
    bottomStops.add((fade.bottomZero - fade.bottomFull) / bottomHeight);
    bottomStops.add(1.0);
    bottomColors.add(canvas);
    bottomColors.add(canvas);

    return [
      _gradientScrim(0, fade.topFull, topColors, topStops),
      _gradientScrim(fade.bottomFull, bottomHeight, bottomColors, bottomStops),
    ];
  }

  Widget _gradientScrim(
    double top,
    double span,
    List<Color> colors,
    List<double> stops,
  ) => Positioned(
    top: top,
    left: 0,
    right: 0,
    height: span,
    child: IgnorePointer(
      child: DecoratedBox(
        decoration: BoxDecoration(
          gradient: LinearGradient(
            begin: Alignment.topCenter,
            end: Alignment.bottomCenter,
            colors: colors,
            stops: stops,
          ),
        ),
      ),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final chat = widget._isChat;
    final safeTop = chat
        ? MediaQuery.viewPaddingOf(context).top
        : MediaQuery.paddingOf(context).top;
    final canvas =
        widget._chatCanvas ??
        LunaBackdropStyle.solidColorOf(context) ??
        LunaColors.pureBlack;

    return LayoutBuilder(
      builder: (context, constraints) {
        final double h = constraints.maxHeight;
        if (!h.isFinite || h < (chat ? 25.0 : 48.0)) return widget.child;

        final topCrisp = chat
            ? safeTop + widget.topCrispOffset
            : (safeTop + widget.topCrispOffset).clamp(safeTop + 16.0, h * 0.45);
        final barTop = (h - widget.bottomBarMargin - widget.bottomBarHeight)
            .clamp(chat ? 0.0 : topCrisp + 2.0, h);

        if (_shaderEnabled &&
            !widget.hasWallpaper &&
            _hShader != null &&
            _vShader != null &&
            ui.ImageFilter.isShaderFilterSupported &&
            h * 0.45 >= safeTop + 12.0) {
          final _EdgeKey key = (
            height: h,
            safeTop: safeTop,
            topCrisp: topCrisp,
            barTop: barTop,
            barBottom: (barTop + widget.bottomBarHeight).clamp(barTop + 1.0, h),
            isChat: chat,
            canvas: canvas,
          );
          if (_cachedKey != key) {
            _cachedFilters = _configureFilters(key);
            _cachedKey = key;
          }
          final (horizontal, vertical) = _cachedFilters!;
          final blurred = LunaSoftEdgePass(
            filter: vertical,
            child: LunaSoftEdgePass(
              filter: horizontal,
              child: ColoredBox(color: canvas, child: widget.child),
            ),
          );
          if (chat) {
            final double headerFadeHeight = (safeTop + 96.0).clamp(
              safeTop + 44.0,
              h * 0.40,
            );
            return Stack(
              fit: StackFit.expand,
              children: <Widget>[
                blurred,
                _gradientScrim(
                  0.0,
                  headerFadeHeight,
                  <Color>[
                    canvas.withValues(alpha: 0.86),
                    canvas.withValues(alpha: 0.56),
                    canvas.withValues(alpha: 0.22),
                    canvas.withValues(alpha: 0.0),
                  ],
                  const <double>[0.0, 0.46, 0.78, 1.0],
                ),
              ],
            );
          }
          final double headerFadeHeight = (safeTop + 74.0).clamp(
            safeTop + 32.0,
            h * 0.35,
          );
          return Stack(
            fit: StackFit.expand,
            children: <Widget>[
              blurred,
              _gradientScrim(
                0.0,
                headerFadeHeight,
                <Color>[
                  canvas.withValues(alpha: 0.94),
                  canvas.withValues(alpha: 0.82),
                  canvas.withValues(alpha: 0.56),
                  canvas.withValues(alpha: 0.22),
                  canvas.withValues(alpha: 0.0),
                ],
                const <double>[0.0, 0.36, 0.62, 0.84, 1.0],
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

        final fade = _fadeBounds(h, safeTop, topCrisp, barTop);
        final key = (fade, h, canvas);
        if (_scrimKey != key) {
          _solidScrims = _buildSolidScrims(fade, h, canvas);
          _scrimKey = key;
        }
        return Stack(
          fit: StackFit.expand,
          children: [widget.child, ..._solidScrims],
        );
      },
    );
  }
}

class LunaSoftEdgePass extends SingleChildRenderObjectWidget {
  const LunaSoftEdgePass({
    super.key,
    required this.filter,
    required super.child,
  });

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
