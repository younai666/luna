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

typedef LunaGalleryPhoto = ({String path, Object tag});

Future<void> showLunaPhotoViewer(
  BuildContext context,
  List<LunaGalleryPhoto> photos,
  Object heroTag,
) {
  final initial = photos.indexWhere((p) => p.tag == heroTag);
  if (initial < 0) return Future.value();
  return _showViewer(context, _PhotoViewer(photos: photos, initial: initial));
}

Future<void> showLunaMemoryPhoto(
  BuildContext context,
  MemoryImage image,
  Object heroTag,
) => _showViewer(context, _PhotoViewer(memory: (image: image, tag: heroTag)));

Future<void> _showViewer(BuildContext context, Widget viewer) {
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
              child: viewer,
            ),
          ),
        ),
      ),
    ),
  );
}

class _PhotoViewer extends StatefulWidget {
  const _PhotoViewer({this.photos = const [], this.initial = 0, this.memory});
  final List<LunaGalleryPhoto> photos;
  final int initial;
  final ({MemoryImage image, Object tag})? memory;

  @override
  State<_PhotoViewer> createState() => _PhotoViewerState();
}

class _PhotoViewerState extends State<_PhotoViewer>
    with TickerProviderStateMixin {
  static const double _maxZoom = 4;
  final TransformationController _transform = TransformationController();
  late final AnimationController _zoom;
  late final _pages = PageController(initialPage: widget.initial);
  late final _pull = AnimationController.unbounded(vsync: this);
  bool _zoomed = false;

  void _onScale() {
    final zoomed = _transform.value.getMaxScaleOnAxis() > 1.01;
    if (zoomed != _zoomed) setState(() => _zoomed = zoomed);
  }

  void _release([double? velocity]) {
    if (_pull.value == 0) return;
    if (velocity != null &&
        (_pull.value > MediaQuery.sizeOf(context).height * .16 ||
            (_pull.value > 24 && velocity > 850))) {
      Navigator.of(context).maybePop();
    } else {
      _pull.animateTo(
        0,
        duration: MediaQuery.disableAnimationsOf(context)
            ? Duration.zero
            : const Duration(milliseconds: 190),
        curve: Curves.easeOutCubic,
      );
    }
  }

  Animation<Matrix4>? _matrix;
  TapDownDetails? _tap;

  @override
  void initState() {
    super.initState();
    _transform.addListener(_onScale);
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
    _pull.dispose();
    _pages.dispose();
    _zoom.dispose();
    _transform.dispose();
    super.dispose();
  }

  Widget _photo(int index) {
    final memory = widget.memory;
    final file = memory == null ? widget.photos[index] : null;
    final image = HeroMode(
      enabled: !MediaQuery.disableAnimationsOf(context),
      child: Hero(
        tag: memory?.tag ?? file!.tag,
        createRectTween: (begin, end) =>
            MaterialRectCenterArcTween(begin: begin, end: end),
        child: RepaintBoundary(
          child: Image(
            image: memory?.image ?? LunaOriginalFileImage(File(file!.path)),
            fit: BoxFit.contain,
            errorBuilder: (_, _, _) =>
                const Center(child: LunaGlyph.photo(size: 32)),
          ),
        ),
      ),
    );
    return Center(
      child: file == null
          ? image
          : LunaPhotoActions(path: file.path, child: image),
    );
  }

  @override
  Widget build(BuildContext context) {
    final reduced = MediaQuery.disableAnimationsOf(context);
    final gallery = widget.photos.length <= 1
        ? _photo(0)
        : PageView.builder(
            controller: _pages,
            physics: _zoomed ? const NeverScrollableScrollPhysics() : null,
            itemCount: widget.photos.length,
            onPageChanged: (_) {
              _zoom.stop();
              _transform.value = Matrix4.identity();
            },
            itemBuilder: (_, index) => _photo(index),
          );
    return AnimatedBuilder(
      animation: _pull,
      builder: (context, child) {
        final dy = reduced ? 0.0 : _pull.value;
        final fraction = (dy / MediaQuery.sizeOf(context).height).clamp(
          0.0,
          1.0,
        );
        return ColoredBox(
          color: Colors.black.withValues(alpha: 1 - fraction),
          child: Transform.translate(offset: Offset(0, dy), child: child),
        );
      },
      child: SafeArea(
        child: Stack(
          children: [
            Positioned.fill(
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTapDown: (details) => _tap = details,
                onDoubleTap: _toggleZoom,
                onVerticalDragStart: _zoomed ? null : (_) => _pull.stop(),
                onVerticalDragUpdate: _zoomed
                    ? null
                    : (details) {
                        _pull.value = (_pull.value + details.delta.dy).clamp(
                          0.0,
                          MediaQuery.sizeOf(context).height,
                        );
                      },
                onVerticalDragCancel: _zoomed ? null : _release,
                onVerticalDragEnd: _zoomed
                    ? null
                    : (details) =>
                          _release(details.velocity.pixelsPerSecond.dy),
                child: InteractiveViewer(
                  transformationController: _transform,
                  panEnabled: _zoomed,
                  onInteractionStart: (_) => _zoom.stop(),
                  maxScale: _maxZoom,
                  child: gallery,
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
        ),
      ),
    );
  }
}
