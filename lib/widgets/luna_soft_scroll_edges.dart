import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';

import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';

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

  final double topCrispOffset;

  final double bottomBarHeight;

  final double bottomBarMargin;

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
          final backdrop = LunaBackdropStyle.maybeOf(context);
          final wallpaperPath = backdrop?.wallpaperPath;
          if (wallpaperPath == null || wallpaperPath.isEmpty) {
            return widget.child;
          }
          final fade = _fadeBounds(h, safeTop, topCrisp, barTop);
          return Stack(
            fit: StackFit.expand,
            children: <Widget>[
              widget.child,
              Positioned.fill(
                child: IgnorePointer(
                  child: _LunaWallpaperEdgeOverlay(
                    path: wallpaperPath,
                    viewport: Size(constraints.maxWidth, h),
                    dpr: MediaQuery.devicePixelRatioOf(context),
                    fade: fade,
                    scrim: backdrop?.wallpaperScrim,
                    fallbackColor:
                        backdrop?.wallpaperFallbackColor ??
                        const Color(0x88000000),
                  ),
                ),
              ),
            ],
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

class _LunaWallpaperEdgeOverlay extends StatefulWidget {
  const _LunaWallpaperEdgeOverlay({
    required this.path,
    required this.viewport,
    required this.dpr,
    required this.fade,
    required this.scrim,
    required this.fallbackColor,
  });

  final String path;
  final Size viewport;
  final double dpr;
  final _FadeBounds fade;
  final LinearGradient? scrim;
  final Color fallbackColor;

  @override
  State<_LunaWallpaperEdgeOverlay> createState() =>
      _LunaWallpaperEdgeOverlayState();
}

class _LunaWallpaperEdgeOverlayState extends State<_LunaWallpaperEdgeOverlay> {
  ImageProvider? _provider;
  ImageStream? _stream;
  ImageStreamListener? _listener;
  ImageInfo? _imageInfo;

  @override
  void initState() {
    super.initState();
    _resolveImage();
  }

  @override
  void didUpdateWidget(covariant _LunaWallpaperEdgeOverlay oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.path != widget.path ||
        oldWidget.viewport != widget.viewport ||
        oldWidget.dpr != widget.dpr) {
      _resolveImage();
    }
  }

  void _detachStream() {
    final stream = _stream;
    final listener = _listener;
    if (stream != null && listener != null) {
      stream.removeListener(listener);
    }
    _stream = null;
    _listener = null;
  }

  void _resolveImage() {
    final nextProvider = LunaCoverFileImage.providerFor(
      widget.path,
      widget.viewport,
      widget.dpr,
    );
    if (nextProvider == _provider && _stream != null) return;
    _detachStream();
    _provider = nextProvider;
    final stream = nextProvider.resolve(
      ImageConfiguration(size: widget.viewport, devicePixelRatio: widget.dpr),
    );
    final listener = ImageStreamListener(
      (ImageInfo info, bool synchronousCall) {
        if (!mounted || _stream != stream) {
          info.dispose();
          return;
        }
        final previous = _imageInfo;
        _imageInfo = info;
        if (synchronousCall) {
          previous?.dispose();
        } else {
          setState(() {});
          previous?.dispose();
        }
      },
      onError: (_, _) {
        if (!mounted || _stream != stream) return;
        final previous = _imageInfo;
        _imageInfo = null;
        previous?.dispose();
        setState(() {});
      },
    );
    _stream = stream;
    _listener = listener;
    stream.addListener(listener);
  }

  @override
  void dispose() {
    _detachStream();
    _imageInfo?.dispose();
    _imageInfo = null;
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final image = _imageInfo?.image;
    if (image == null) return const SizedBox.shrink();
    return RepaintBoundary(
      child: CustomPaint(
        painter: _WallpaperEdgePainter(
          image: image,
          dpr: widget.dpr,
          fade: widget.fade,
          scrim: widget.scrim,
          fallbackColor: widget.fallbackColor,
        ),
        size: Size.infinite,
      ),
    );
  }
}

class _WallpaperEdgePainter extends CustomPainter {
  _WallpaperEdgePainter({
    required this.image,
    required this.dpr,
    required this.fade,
    required this.scrim,
    required this.fallbackColor,
  });

  static const int _stripCount = 24;

  final ui.Image image;
  final double dpr;
  final _FadeBounds fade;
  final LinearGradient? scrim;
  final Color fallbackColor;

  static Color _sampleGradient(LinearGradient gradient, double t) {
    final colors = gradient.colors;
    if (colors.isEmpty) return const Color(0x00000000);
    if (colors.length == 1) return colors.first;
    final clamped = t.clamp(0.0, 1.0);
    final stops = gradient.stops;
    if (stops == null || stops.length != colors.length) {
      final scaled = clamped * (colors.length - 1);
      final i = scaled.floor().clamp(0, colors.length - 2);
      return Color.lerp(colors[i], colors[i + 1], scaled - i)!;
    }
    if (clamped <= stops.first) return colors.first;
    if (clamped >= stops.last) return colors.last;
    for (int i = 0; i < stops.length - 1; i++) {
      final a = stops[i];
      final b = stops[i + 1];
      if (clamped >= a && clamped <= b) {
        final span = b - a;
        return span <= 1e-6
            ? colors[i + 1]
            : Color.lerp(colors[i], colors[i + 1], (clamped - a) / span)!;
      }
    }
    return colors.last;
  }

  @override
  void paint(Canvas canvas, Size size) {
    if (size.isEmpty || image.width <= 0 || image.height <= 0) return;
    final safeDpr = math.max(0.5, dpr);
    double snap(double y) => (y * safeDpr).roundToDouble() / safeDpr;

    final imageSize = Size(image.width.toDouble(), image.height.toDouble());
    final fitted = applyBoxFit(BoxFit.cover, imageSize, size);
    final srcFull = Alignment.center.inscribe(
      fitted.source,
      Offset.zero & imageSize,
    );
    final imagePaint = Paint()..filterQuality = FilterQuality.low;
    final scrimPaint = Paint()..style = PaintingStyle.fill;

    void paintSlice(double rawY0, double rawY1, double alpha) {
      final y0 = snap(rawY0).clamp(0.0, size.height);
      final y1 = snap(rawY1).clamp(0.0, size.height);
      if (y1 - y0 <= 1e-4 || alpha <= 1e-3) return;
      final tMid = ((y0 + y1) * 0.5 / size.height).clamp(0.0, 1.0);
      final rawScrim = scrim == null
          ? fallbackColor
          : _sampleGradient(scrim!, tMid);
      final s = rawScrim.a;
      // Composite wallpaper + scrim in exact algebraic equivalence to
      // dstIn masking of (scrim over wallpaper) without any saveLayer.
      final alphaS = (alpha * s).clamp(0.0, 1.0);
      final denom = 1.0 - alphaS;
      final alphaW = denom <= 1e-6
          ? 0.0
          : ((alpha * (1.0 - s)) / denom).clamp(0.0, 1.0);
      final dst = Rect.fromLTRB(0.0, y0, size.width, y1);
      if (alphaW > 1e-3) {
        final srcY0 = srcFull.top + (y0 / size.height) * srcFull.height;
        final srcY1 = srcFull.top + (y1 / size.height) * srcFull.height;
        imagePaint.color = Color.fromRGBO(255, 255, 255, alphaW);
        canvas.drawImageRect(
          image,
          Rect.fromLTRB(srcFull.left, srcY0, srcFull.right, srcY1),
          dst,
          imagePaint,
        );
      }
      if (alphaS > 1e-3) {
        scrimPaint.color = rawScrim.withValues(alpha: alphaS);
        canvas.drawRect(dst, scrimPaint);
      }
    }

    if (fade.topZero > 0.0) {
      paintSlice(0.0, fade.topZero, 1.0);
    }
    final topSpan = fade.topFull - fade.topZero;
    if (topSpan > 0.5) {
      for (int i = 0; i < _stripCount; i++) {
        final y0 = fade.topZero + topSpan * (i / _stripCount);
        final y1 = fade.topZero + topSpan * ((i + 1) / _stripCount);
        final t = (i + 0.5) / _stripCount;
        final eased = t * t * (3.0 - 2.0 * t);
        paintSlice(y0, y1, 1.0 - eased);
      }
    }
    final bottomSpan = fade.bottomZero - fade.bottomFull;
    if (bottomSpan > 0.5) {
      for (int i = 0; i < _stripCount; i++) {
        final y0 = fade.bottomFull + bottomSpan * (i / _stripCount);
        final y1 = fade.bottomFull + bottomSpan * ((i + 1) / _stripCount);
        final t = (i + 0.5) / _stripCount;
        final eased = t * t * (3.0 - 2.0 * t);
        paintSlice(y0, y1, eased);
      }
    }
    if (size.height > fade.bottomZero) {
      paintSlice(fade.bottomZero, size.height, 1.0);
    }
  }

  @override
  bool shouldRepaint(covariant _WallpaperEdgePainter oldDelegate) =>
      oldDelegate.image != image ||
      oldDelegate.dpr != dpr ||
      oldDelegate.fade != fade ||
      oldDelegate.scrim != scrim ||
      oldDelegate.fallbackColor != fallbackColor;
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
    engineLayer = null;
    markNeedsAddToScene();
  }
}
