import 'dart:io';
import 'dart:isolate';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';

import 'luna_gif_thumbnail.dart';

/// Keeps native pixels while bounding how much decoded media survives offscreen.
class LunaOriginalFileImage extends FileImage {
  const LunaOriginalFileImage(super.file);

  static const int _retainedByteLimit = 24 * 1024 * 1024;

  @override
  ImageStreamCompleter loadImage(FileImage key, ImageDecoderCallback decode) {
    late final ImageStreamCompleter stream;
    stream = super.loadImage(key, (buffer, {getTargetSize}) {
      return decode(
        buffer,
        getTargetSize: (width, height) {
          if (width * height * 4 > _retainedByteLimit) {
            stream.addOnLastListenerRemovedCallback(() {
              // The decoded frame can still be shared by a Hero or another view.
              PaintingBinding.instance.imageCache.evict(
                key,
                includeLive: false,
              );
            });
          }
          return const ui.TargetImageSize();
        },
      );
    });
    return stream;
  }
}

/// Displays a local image at the resolution required by its cover crop.
class LunaCoverFileImage extends StatelessWidget {
  const LunaCoverFileImage({
    super.key,
    required this.path,
    this.errorBuilder,
    this.resizeGif = false,
  });

  final String path;
  final bool resizeGif;
  final ImageErrorWidgetBuilder? errorBuilder;

  @override
  Widget build(BuildContext context) {
    final double dpr = MediaQuery.devicePixelRatioOf(context);
    return LayoutBuilder(
      builder: (context, constraints) {
        final File file = File(path);
        final double width = constraints.maxWidth;
        final double height = constraints.maxHeight;
        final FileImage provider;
        if (width.isFinite && width > 0 && height.isFinite && height > 0) {
          provider = _CoverFileImage(
            file,
            _bucket(width * dpr),
            _bucket(height * dpr),
            resizeGif,
          );
        } else {
          provider = FileImage(file);
        }
        return Image(
          image: provider,
          fit: BoxFit.cover,
          gaplessPlayback: true,
          errorBuilder: errorBuilder,
        );
      },
    );
  }

  // Round up to physical-pixel buckets so small constraint changes reuse a
  // decode while retaining at least one image pixel per screen pixel.
  static int _bucket(double physicalPixels) =>
      (physicalPixels / 64).ceil() * 64;
}

class _CoverFileImage extends FileImage {
  const _CoverFileImage(
    super.file,
    this.coverWidth,
    this.coverHeight,
    this.resizeGif,
  );

  final int coverWidth;
  final int coverHeight;
  final bool resizeGif;

  @override
  ImageStreamCompleter loadImage(FileImage key, ImageDecoderCallback decode) {
    if (resizeGif) {
      return MultiFrameImageStreamCompleter(
        codec: _loadGifPreview(file.path, coverWidth, coverHeight, decode),
        scale: scale,
        debugLabel: file.path,
      );
    }
    return super.loadImage(key, (buffer, {getTargetSize}) {
      return decode(
        buffer,
        getTargetSize: (int width, int height) {
          final double scale = math.max(
            coverWidth / width,
            coverHeight / height,
          );
          if (scale >= 1.0) return const ui.TargetImageSize();
          // Specify one axis so Flutter keeps the original aspect ratio.
          return coverWidth * height >= coverHeight * width
              ? ui.TargetImageSize(width: coverWidth)
              : ui.TargetImageSize(height: coverHeight);
        },
      );
    });
  }

  @override
  bool operator ==(Object other) =>
      other is _CoverFileImage &&
      other.file.path == file.path &&
      other.coverWidth == coverWidth &&
      other.coverHeight == coverHeight &&
      other.resizeGif == resizeGif;

  @override
  int get hashCode =>
      Object.hash(file.path, coverWidth, coverHeight, resizeGif);
}

Future<ui.Codec> _loadGifPreview(
  String path,
  int width,
  int height,
  ImageDecoderCallback decode,
) async {
  final bytes = await Isolate.run(() {
    final original = File(path).readAsBytesSync();
    try {
      return resizeGifForCover(original, width, height);
    } on FormatException {
      // Keep compatibility with animations the native codec can recover.
      return original;
    }
  }, debugName: 'Luna GIF thumbnail');
  return decode(await ui.ImmutableBuffer.fromUint8List(bytes));
}
