import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/theme/luna_monet.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_photo_actions.dart';

Future<void> showLunaPhotoViewer(
  BuildContext context,
  String path,
  Object heroTag,
) {
  return _showViewer(context, LunaOriginalFileImage(File(path)), heroTag, path);
}

Future<void> showLunaMemoryPhoto(
  BuildContext context,
  MemoryImage image,
  Object heroTag,
) => _showViewer(context, image, heroTag, null);

Future<void> _showViewer(
  BuildContext context,
  ImageProvider image,
  Object heroTag,
  String? path,
) {
  final reducedMotion = MediaQuery.disableAnimationsOf(context);
  final LunaResolvedTheme viewerTheme = LunaThemeResolver.resolve(
    LunaRustBridge.appearanceConfig.value,
    platformBrightness: Brightness.dark,
    systemAccent: LunaMonetService.systemAccent.value,
    preferChatWallpaper: true,
    brightnessOverride: Brightness.dark,
  );
  return Navigator.of(context).push<void>(
    PageRouteBuilder<void>(
      opaque: false,
      barrierColor: Colors.transparent,
      transitionDuration: reducedMotion
          ? Duration.zero
          : const Duration(milliseconds: 300),
      reverseTransitionDuration: reducedMotion
          ? Duration.zero
          : const Duration(milliseconds: 230),
      pageBuilder: (context, animation, _) => FadeTransition(
        opacity: animation.drive(CurveTween(curve: Curves.easeOutCubic)),
        child: LunaThemeScope(
          resolved: viewerTheme,
          child: prism.Theme(
            data: viewerTheme.prismTheme,
            child: LunaBackdropStyle(
              solidColor: LunaColors.pureBlack,
              child: ColoredBox(
                color: Colors.black,
                child: SafeArea(
                  child: _PhotoViewer(
                    image: image,
                    path: path,
                    heroTag: heroTag,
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

class _PhotoViewer extends StatefulWidget {
  const _PhotoViewer({
    required this.image,
    required this.path,
    required this.heroTag,
  });
  final String? path;
  final ImageProvider image;
  final Object heroTag;

  @override
  State<_PhotoViewer> createState() => _PhotoViewerState();
}

class _PhotoViewerState extends State<_PhotoViewer>
    with SingleTickerProviderStateMixin {
  static const double _maxZoom = 4;
  final TransformationController _transform = TransformationController();
  late final AnimationController _zoom;
  Animation<Matrix4>? _matrix;
  TapDownDetails? _tap;

  @override
  void initState() {
    super.initState();
    _zoom =
        AnimationController(
          vsync: this,
          duration: const Duration(milliseconds: 210),
        )..addListener(() {
          if (_matrix case final matrix?) _transform.value = matrix.value;
        });
  }

  void _toggleZoom() {
    final point = _tap?.localPosition;
    if (point == null) return;
    final zoomIn = _transform.value.getMaxScaleOnAxis() < 1.01;
    const scale = 2.5;
    final end = Matrix4.identity();
    if (zoomIn) {
      end.setTranslationRaw(
        -point.dx * (scale - 1),
        -point.dy * (scale - 1),
        0,
      );
      end.scaleByDouble(scale, scale, 1, 1);
    }
    if (MediaQuery.disableAnimationsOf(context)) {
      _transform.value = end;
      return;
    }
    _matrix = Matrix4Tween(
      begin: _transform.value,
      end: end,
    ).animate(_zoom.drive(CurveTween(curve: Curves.easeOutCubic)));
    unawaited(_zoom.forward(from: 0));
  }

  @override
  void dispose() {
    _zoom.dispose();
    _transform.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final photo = HeroMode(
      enabled: !MediaQuery.disableAnimationsOf(context),
      child: Hero(
        tag: widget.heroTag,
        createRectTween: (begin, end) =>
            MaterialRectCenterArcTween(begin: begin, end: end),
        child: RepaintBoundary(
          child: Image(
            image: widget.image,
            fit: BoxFit.contain,
            gaplessPlayback: true,
            errorBuilder: (_, _, _) =>
                const Center(child: LunaGlyph.photo(size: 32)),
          ),
        ),
      ),
    );
    return Stack(
      children: [
        Positioned.fill(
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTapDown: (details) => _tap = details,
            onDoubleTap: _toggleZoom,
            child: InteractiveViewer(
              transformationController: _transform,
              onInteractionStart: (_) => _zoom.stop(),
              maxScale: _maxZoom,
              child: Center(
                child: widget.path == null
                    ? photo
                    : LunaPhotoActions(path: widget.path!, child: photo),
              ),
            ),
          ),
        ),
        Positioned(
          right: 12,
          top: 8,
          child: LiquidGlassCircleButton(
            size: 46,
            rimIntensity: .62,
            semanticsLabel: '关闭图片',
            onTap: () => Navigator.of(context).pop(),
            child: LunaGlyph.close(
              size: 18,
              color: LunaBackdropStyle.glassForegroundOf(context),
            ),
          ),
        ),
      ],
    );
  }
}
