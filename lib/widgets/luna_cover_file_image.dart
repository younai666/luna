import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';

/// Displays a local image at the resolution required by its cover crop.
class LunaCoverFileImage extends StatelessWidget {
  const LunaCoverFileImage({super.key, required this.path, this.errorBuilder});

  final String path;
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
  static int _bucket(double physicalPixels) => (physicalPixels / 64).ceil() * 64;
}

class _CoverFileImage extends FileImage {
  const _CoverFileImage(super.file, this.coverWidth, this.coverHeight);

  final int coverWidth;
  final int coverHeight;

  @override
  ImageStreamCompleter loadImage(FileImage key, ImageDecoderCallback decode) {
    return super.loadImage(key, (buffer, {getTargetSize}) {
      return decode(buffer, getTargetSize: (int width, int height) {
        final double scale = math.max(coverWidth / width, coverHeight / height);
        if (scale >= 1.0) return const ui.TargetImageSize();
        // Specify one axis so Flutter keeps the original aspect ratio.
        return coverWidth * height >= coverHeight * width
            ? ui.TargetImageSize(width: coverWidth)
            : ui.TargetImageSize(height: coverHeight);
      });
    });
  }

  @override
  bool operator ==(Object other) =>
      other is _CoverFileImage &&
      other.file.path == file.path &&
      other.coverWidth == coverWidth &&
      other.coverHeight == coverHeight;

  @override
  int get hashCode => Object.hash(file.path, coverWidth, coverHeight);
}
