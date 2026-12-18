import 'dart:io';
import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/widgets.dart';

/// Caches the asynchronous existence check for the current wallpaper path.
class LunaWallpaperAvailability extends StatefulWidget {
  const LunaWallpaperAvailability({
    super.key,
    required this.path,
    required this.builder,
  }) : sampleOver = null,
       _backdrop = null;

  const LunaWallpaperAvailability.backdrop({
    super.key,
    required this.path,
    required this.sampleOver,
    required Widget Function(BuildContext, String?, LunaWallpaperLight?)
    builder,
  }) : builder = null,
       _backdrop = builder;

  final String path;
  final Color? sampleOver;
  final Widget Function(BuildContext, String?)? builder;
  final Widget Function(BuildContext, String?, LunaWallpaperLight?)? _backdrop;

  @override
  State<LunaWallpaperAvailability> createState() =>
      _LunaWallpaperAvailabilityState();
}

class _LunaWallpaperAvailabilityState extends State<LunaWallpaperAvailability> {
  String? _existingPath;
  _Sample? _sample;
  // Persisted backgrounds get unique file names. Retain just one thumbnail.
  static ({String path, _Sample sample})? _last;
  int _generation = 0;

  @override
  void initState() {
    super.initState();
    _checkPath();
  }

  @override
  void didUpdateWidget(covariant LunaWallpaperAvailability oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.path != oldWidget.path ||
        (widget.sampleOver == null) != (oldWidget.sampleOver == null)) {
      _checkPath();
    }
  }

  Future<void> _checkPath() async {
    final generation = ++_generation;
    final path = widget.path;
    if (path.isEmpty) {
      _existingPath = null;
      _sample = null;
      return;
    }
    String? existingPath;
    _Sample? sample;
    try {
      if (await File(path).exists() && mounted && generation == _generation) {
        if (widget.sampleOver != null) {
          final last = _last;
          sample = last?.path == path
              ? last!.sample
              : await _Sample.decode(path);
          if (mounted && generation == _generation) {
            _last = (path: path, sample: sample);
          }
        }
        existingPath = path;
      }
    } on Exception catch (error) {
      // A deleted or invalid image must not leave dark ink on a dark canvas.
      if (widget.sampleOver != null) debugPrint('Wallpaper decode: $error');
    }
    if (mounted &&
        generation == _generation &&
        (_existingPath != existingPath || _sample != sample)) {
      setState(() {
        _existingPath = existingPath;
        _sample = sample;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final backdrop = widget._backdrop;
    if (backdrop == null) return widget.builder!(context, _existingPath);
    final base = widget.sampleOver;
    final light = base == null
        ? null
        : _sample?.resolve(MediaQuery.sizeOf(context), base);
    return backdrop(context, _existingPath, light);
  }
}

class _Sample {
  _Sample(this.rgba, this.aspect);
  final Uint8List rgba;
  final double aspect;
  (Size, Color)? _key;
  late LunaWallpaperLight _light;

  static Future<_Sample> decode(String path) async {
    final buffer = await ui.ImmutableBuffer.fromFilePath(path);
    ui.ImageDescriptor? descriptor;
    ui.Codec? codec;
    ui.Image? image;
    try {
      descriptor = await ui.ImageDescriptor.encoded(buffer);
      codec = await descriptor.instantiateCodec(
        targetWidth: 48,
        targetHeight: 48,
      );
      image = (await codec.getNextFrame()).image;
      final data = await image.toByteData(format: ui.ImageByteFormat.rawRgba);
      if (data == null) throw const FormatException('Missing RGBA pixels');
      return _Sample(
        data.buffer.asUint8List(),
        descriptor.width / descriptor.height,
      );
    } finally {
      image?.dispose();
      codec?.dispose();
      descriptor?.dispose();
      buffer.dispose();
    }
  }

  LunaWallpaperLight resolve(Size viewport, Color base) {
    if (_key != (viewport, base)) {
      _light = LunaWallpaperLight.fromPixels(rgba, aspect, viewport, base);
      _key = (viewport, base);
    }
    return _light;
  }
}

/// One ink tone for the page; a varying veil for sky, conversation and composer.
class LunaWallpaperLight {
  const LunaWallpaperLight._(this.light, this.scrim);
  final bool light;
  final LinearGradient scrim;

  static LunaWallpaperLight fromPixels(
    Uint8List rgba,
    double aspect,
    Size viewport,
    Color base,
  ) {
    // The square thumbnail is stretched. Only sample the visible BoxFit.cover crop.
    const side = 48;
    final ratio = viewport.isEmpty ? 1.0 : viewport.aspectRatio / aspect;
    final w = (side * ratio).round().clamp(1, side);
    final h = (side / ratio).round().clamp(1, side);
    final x0 = (side - w) ~/ 2;
    final y0 = (side - h) ~/ 2;
    final background = .2126 * base.r + .7152 * base.g + .0722 * base.b;
    final regions = <(double, double)>[];
    for (var band = 0; band < 3; band++) {
      final start = y0 + h * band ~/ 3;
      final end = math.max(start + 1, y0 + h * (band + 1) ~/ 3);
      var sum = 0.0, squares = 0.0;
      for (var y = start; y < end; y++) {
        for (var x = x0; x < x0 + w; x++) {
          final i = (y * side + x) * 4;
          // rawRgba is premultiplied, so transparent pixels reveal the base.
          final luma =
              (.2126 * rgba[i] +
                  .7152 * rgba[i + 1] +
                  .0722 * rgba[i + 2] +
                  background * (255 - rgba[i + 3])) /
              255;
          sum += luma;
          squares += luma * luma;
        }
      }
      final count = (end - start) * w;
      final mean = sum / count;
      regions.add((
        mean,
        math.sqrt(math.max(0, squares / count - mean * mean)),
      ));
    }
    final light = regions.fold<double>(0, (sum, r) => sum + r.$1) / 3 > .59;
    final tint = light ? const Color(0xFFFFFFFF) : const Color(0xFF000000);
    Color veil((double, double) region) {
      final (mean, deviation) = region;
      // Estimate the bright/dark extremes rather than dimming flat images.
      final risk = ((light ? 1 - mean : mean) + 1.5 * deviation).clamp(
        .01,
        1.0,
      );
      final alpha = (1 - (light ? .30 : .39) / risk).clamp(.045, .70);
      return tint.withValues(alpha: alpha);
    }

    return LunaWallpaperLight._(
      light,
      LinearGradient(
        begin: Alignment.topCenter,
        end: Alignment.bottomCenter,
        stops: const [.16, .5, .84],
        colors: regions.map(veil).toList(),
      ),
    );
  }
}
