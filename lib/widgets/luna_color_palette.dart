import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/semantics.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/theme/luna_monet.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';

/// A transient preview. Only the explicit check button returns a color to save.
Future<Color?> showLunaColorPalette(
  BuildContext anchorContext, {
  required Color initialColor,
  required Color? backdrop,
  required bool editsBackdrop,
  required ValueChanged<Color> onPreview,
}) {
  final anchorBox = anchorContext.findRenderObject()! as RenderBox;
  final anchor = anchorBox.localToGlobal(Offset.zero) & anchorBox.size;
  final reduceMotion = MediaQuery.disableAnimationsOf(anchorContext);
  final LunaResolvedTheme? anchorResolved = LunaThemeScope.maybeOf(
    anchorContext,
  );
  final prism.ThemeData anchorPrismTheme = prism.Theme.of(anchorContext);
  final ThemeData anchorMaterialTheme = Theme.of(anchorContext);
  return showGeneralDialog<Color>(
    context: anchorContext,
    barrierDismissible: true,
    barrierLabel: '取消自定义颜色',
    barrierColor: Colors.transparent,
    transitionDuration: reduceMotion
        ? Duration.zero
        : const Duration(milliseconds: 240),
    transitionBuilder: (_, animation, _, child) => FadeTransition(
      opacity: animation.drive(CurveTween(curve: LunaGlassMotion.ease)),
      child: child,
    ),
    pageBuilder: (context, animation, _) => LayoutBuilder(
      builder: (context, constraints) {
        final viewport = constraints.biggest;
        final safe = MediaQuery.paddingOf(context);
        final screen = (Offset.zero & viewport).deflate(12);
        final bounds = Rect.fromLTRB(
          screen.left + safe.left,
          screen.top + safe.top,
          screen.right - safe.right,
          screen.bottom - safe.bottom,
        );
        final width = math.min(252.0, bounds.width);
        final height = math.min(204.0, bounds.height);
        const gap = 8.0;
        final before = anchor.top - bounds.top;
        final after = bounds.bottom - anchor.bottom;
        final placeAbove = after < height + gap && before > after;
        final left = (anchor.center.dx - width / 2).clamp(
          bounds.left,
          bounds.right - width,
        );
        final top =
            (placeAbove ? anchor.top - height - gap : anchor.bottom + gap)
                .clamp(bounds.top, bounds.bottom - height);
        final origin = Alignment(
          ((anchor.center.dx - left) * 2 / width - 1).clamp(-1.0, 1.0),
          placeAbove ? 1.0 : -1.0,
        );
        return Stack(
          children: [
            Positioned(
              left: left,
              top: top,
              width: width,
              height: height,
              child: LiquidGlassTransformScope(
                repaint: animation,
                child: ScaleTransition(
                  alignment: origin,
                  scale: animation.drive(
                    Tween<double>(
                      begin: 0.94,
                      end: 1.0,
                    ).chain(CurveTween(curve: LunaGlassMotion.ease)),
                  ),
                  child: anchorResolved == null
                      ? _LunaColorPalette(
                          initialColor: initialColor,
                          backdrop: backdrop,
                          editsBackdrop: editsBackdrop,
                          onPreview: onPreview,
                        )
                      : LunaThemeScope(
                          resolved: anchorResolved,
                          child: prism.Theme(
                            data: anchorPrismTheme,
                            child: Theme(
                              data: anchorMaterialTheme,
                              child: _LunaColorPalette(
                                initialColor: initialColor,
                                backdrop: backdrop,
                                editsBackdrop: editsBackdrop,
                                onPreview: onPreview,
                              ),
                            ),
                          ),
                        ),
                ),
              ),
            ),
          ],
        );
      },
    ),
  );
}

class _LunaColorPalette extends StatefulWidget {
  const _LunaColorPalette({
    required this.initialColor,
    required this.backdrop,
    required this.editsBackdrop,
    required this.onPreview,
  });

  final Color initialColor;
  final Color? backdrop;
  final bool editsBackdrop;
  final ValueChanged<Color> onPreview;

  @override
  State<_LunaColorPalette> createState() => _LunaColorPaletteState();
}

class _LunaColorPaletteState extends State<_LunaColorPalette> {
  late HSVColor _selection = HSVColor.fromColor(widget.initialColor);

  static const _saturationUp = CustomSemanticsAction(label: '提高饱和度');
  static const _saturationDown = CustomSemanticsAction(label: '降低饱和度');

  void _select(HSVColor next) {
    if (next == _selection) return;
    final previous = _selection.toColor();
    setState(() => _selection = next);
    final color = next.toColor();
    if (color != previous) widget.onPreview(color);
  }

  void _pickPlane(Offset position, Size size) {
    _select(
      _selection
          .withSaturation((position.dx / size.width).clamp(0.0, 1.0))
          .withValue(1.0 - (position.dy / size.height).clamp(0.0, 1.0)),
    );
  }

  void _adjustSaturation(double delta) => _select(
    _selection.withSaturation((_selection.saturation + delta).clamp(0.0, 1.0)),
  );

  HSVColor _withBrightnessDelta(double delta) =>
      _selection.withValue((_selection.value + delta).clamp(0.0, 1.0));

  String _planeDescription(HSVColor value) =>
      '${(value.saturation * 100).round()}%，${(value.value * 100).round()}%';

  @override
  Widget build(BuildContext context) {
    final color = _selection.toColor();
    final Color? effectiveBackdrop = widget.editsBackdrop
        ? color
        : widget.backdrop;
    final LunaResolvedTheme? baseResolved = LunaThemeScope.maybeOf(context);
    final Widget body = LunaBackdropStyle(
      solidColor: effectiveBackdrop,
      child: Builder(
        builder: (context) {
          final bool isStandard =
              LunaThemeScope.surfaceStyleOf(context) ==
              LunaSurfaceStyle.standard;
          final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
          final foreground = LunaBackdropStyle.glassForegroundOf(context);
          final Widget inner = Material(
            type: MaterialType.transparency,
            child: Column(
              children: [
                Expanded(
                  child: Padding(
                    padding: const EdgeInsets.only(right: 4),
                    child: _buildColorPlane(color),
                  ),
                ),
                const SizedBox(height: 3),
                SizedBox(
                  height: 46,
                  child: Row(
                    children: [
                      Expanded(child: _buildHueSlider()),
                      Semantics(
                        button: true,
                        label: '应用颜色',
                        child: Tooltip(
                          message: '应用颜色',
                          child: SizedBox.square(
                            dimension: 38,
                            child: prism.PressSurface(
                              key: const Key('luna_color_palette_apply'),
                              fill: isStandard
                                  ? scheme.primaryContainer
                                  : foreground.withValues(alpha: 0.14),
                              shape: const CircleBorder(),
                              onPressed: () {
                                HapticFeedback.selectionClick();
                                Navigator.of(context).pop(color);
                              },
                              child: Center(
                                child: LunaGlyph.check(
                                  size: 18,
                                  color: isStandard
                                      ? scheme.onPrimaryContainer
                                      : foreground,
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          );
          if (isStandard) {
            return LunaSurface(
              level: prism.SurfaceLevel.floatingOf(scheme),
              borderRadius: prism.AppCorner.xxl,
              borderSide: LunaSurface.floatingBorderSideOf(
                context,
                alwaysOnPureBlack: true,
              ),
              shadows: LunaSurface.floatingShadowsOf(context, prominent: true),
              padding: const EdgeInsets.fromLTRB(13, 13, 11, 7),
              child: inner,
            );
          }
          return LiquidGlassCard(
            borderRadius: 30,
            padding: const EdgeInsets.fromLTRB(13, 13, 9, 7),
            rimIntensity: 0.70,
            frostStrength: 0.62,
            rimAngleRad: -0.34,
            child: inner,
          );
        },
      ),
    );
    if (baseResolved == null || effectiveBackdrop == null) return body;
    final Brightness targetBrightness = LunaColors.isLight(effectiveBackdrop)
        ? Brightness.light
        : Brightness.dark;
    if (targetBrightness == baseResolved.brightness) return body;
    final LunaResolvedTheme adapted = LunaThemeResolver.resolve(
      LunaRustBridge.appearanceConfig.value,
      platformBrightness: MediaQuery.platformBrightnessOf(context),
      systemAccent: LunaMonetService.systemAccent.value,
      brightnessOverride: targetBrightness,
    );
    return LunaThemeScope(
      resolved: adapted,
      child: prism.Theme(
        data: adapted.prismTheme,
        child: Theme(data: adapted.materialTheme, child: body),
      ),
    );
  }

  Widget _buildColorPlane(Color color) {
    final activeHue = HSVColor.fromAHSV(
      1.0,
      _selection.hue,
      1.0,
      1.0,
    ).toColor();
    return Semantics(
      label: '颜色饱和度与亮度',
      value: _planeDescription(_selection),
      increasedValue: _planeDescription(_withBrightnessDelta(0.05)),
      decreasedValue: _planeDescription(_withBrightnessDelta(-0.05)),
      onIncrease: () => _select(_withBrightnessDelta(0.05)),
      onDecrease: () => _select(_withBrightnessDelta(-0.05)),
      customSemanticsActions: {
        _saturationUp: () => _adjustSaturation(0.05),
        _saturationDown: () => _adjustSaturation(-0.05),
      },
      child: ClipRRect(
        borderRadius: BorderRadius.circular(19),
        child: LayoutBuilder(
          builder: (context, constraints) {
            final size = constraints.biggest;
            const thumbRadius = 8.0;
            final center = Offset(
              _selection.saturation * size.width,
              (1.0 - _selection.value) * size.height,
            );
            return GestureDetector(
              key: const Key('luna_color_palette_plane'),
              excludeFromSemantics: true,
              onPanDown: (event) => _pickPlane(event.localPosition, size),
              onPanUpdate: (event) => _pickPlane(event.localPosition, size),
              child: Stack(
                fit: StackFit.expand,
                children: [
                  DecoratedBox(
                    decoration: BoxDecoration(
                      gradient: LinearGradient(
                        colors: [Colors.white, activeHue],
                      ),
                    ),
                  ),
                  const DecoratedBox(
                    decoration: BoxDecoration(
                      gradient: LinearGradient(
                        begin: Alignment.topCenter,
                        end: Alignment.bottomCenter,
                        colors: [Colors.transparent, Colors.black],
                      ),
                    ),
                  ),
                  Positioned(
                    left:
                        center.dx.clamp(thumbRadius, size.width - thumbRadius) -
                        thumbRadius,
                    top:
                        center.dy.clamp(
                          thumbRadius,
                          size.height - thumbRadius,
                        ) -
                        thumbRadius,
                    width: thumbRadius * 2,
                    height: thumbRadius * 2,
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        shape: BoxShape.circle,
                        color: color,
                        border: Border.all(color: Colors.white, width: 2),
                        boxShadow: const [
                          BoxShadow(color: Color(0xA6000000), blurRadius: 3),
                        ],
                      ),
                    ),
                  ),
                ],
              ),
            );
          },
        ),
      ),
    );
  }

  Widget _buildHueSlider() {
    return Stack(
      alignment: Alignment.center,
      children: [
        const Positioned(
          left: 10,
          right: 10,
          height: 9,
          child: DecoratedBox(
            decoration: ShapeDecoration(
              shape: StadiumBorder(),
              gradient: LinearGradient(
                colors: [
                  Color(0xFFFF0000),
                  Color(0xFFFFFF00),
                  Color(0xFF00FF00),
                  Color(0xFF00FFFF),
                  Color(0xFF0000FF),
                  Color(0xFFFF00FF),
                  Color(0xFFFF0000),
                ],
              ),
            ),
          ),
        ),
        SliderTheme(
          data: SliderTheme.of(context).copyWith(
            activeTrackColor: Colors.transparent,
            inactiveTrackColor: Colors.transparent,
            thumbColor: Colors.white,
            thumbShape: const RoundSliderThumbShape(enabledThumbRadius: 6),
            overlayShape: const RoundSliderOverlayShape(overlayRadius: 10),
          ),
          child: Slider(
            key: const Key('luna_color_palette_hue'),
            value: _selection.hue,
            max: 360.0,
            padding: const EdgeInsets.symmetric(horizontal: 10),
            semanticFormatterCallback: (hue) => '色相 ${hue.round()}°',
            onChanged: (hue) => _select(_selection.withHue(hue)),
          ),
        ),
      ],
    );
  }
}
