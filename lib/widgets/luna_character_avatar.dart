import 'dart:io';

import 'package:flutter/material.dart';

import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_wallpaper_availability.dart';

/// Cute circular character avatar that displays a persisted local image when
/// available and falls back to a restrained, deterministic monogram badge
/// tailored to both dark and light Liquid Glass backdrops.
class LunaCharacterAvatar extends StatelessWidget {
  const LunaCharacterAvatar({
    super.key,
    required this.cardId,
    required this.displayName,
    this.avatarPath = '',
    this.size = 50.0,
    this.cornerRadius,
    this.adaptiveMonogram = false,
  });

  final String cardId;
  final String displayName;
  final String avatarPath;
  final double size;
  final double? cornerRadius;
  final bool adaptiveMonogram;

  static const List<(Color, Color)> _darkPalettes = <(Color, Color)>[
    (Color(0xFF42324B), Color(0xFF282032)),
    (Color(0xFF2F3E4E), Color(0xFF1D2733)),
    (Color(0xFF4B3736), Color(0xFF2F2121)),
    (Color(0xFF2F443E), Color(0xFF1E2D29)),
    (Color(0xFF473E2D), Color(0xFF2B251B)),
    (Color(0xFF393652), Color(0xFF232136)),
  ];

  static const List<(Color, Color)> _lightPalettes = <(Color, Color)>[
    (Color(0xFFEBD9E4), Color(0xFFDCC3D2)),
    (Color(0xFFD8E4EE), Color(0xFFC3D5E5)),
    (Color(0xFFEDDCD6), Color(0xFFE0C8BF)),
    (Color(0xFFD7E7DF), Color(0xFFC2D9CD)),
    (Color(0xFFECE4D2), Color(0xFFDFD3BA)),
    (Color(0xFFDFDCEF), Color(0xFFCCC7E3)),
  ];

  static String _initialOf(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) return 'L';
    return trimmed.characters.first.toUpperCase();
  }

  static int _paletteIndex(String seed) {
    var hash = 2166136261;
    for (final unit in seed.codeUnits) {
      hash ^= unit;
      hash = (hash * 16777619) & 0x7fffffff;
    }
    return hash % _darkPalettes.length;
  }

  @override
  Widget build(BuildContext context) {
    final bool isLight =
        LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light;
    final Color ink = LunaBackdropStyle.glassForegroundOf(context);
    final Color borderColor = ink.withValues(alpha: isLight ? 0.14 : 0.18);
    final radius = cornerRadius;
    final borderWidth = radius == null ? .75 : .5;

    return LunaWallpaperAvailability(
      path: avatarPath,
      builder: (context, existingPath) {
        final Widget content = existingPath != null
            ? Image.file(
                File(existingPath),
                key: ValueKey<String>(existingPath),
                width: size,
                height: size,
                fit: BoxFit.cover,
                gaplessPlayback: true,
                cacheWidth: (size * MediaQuery.devicePixelRatioOf(context))
                    .round()
                    .clamp(64, 512),
                errorBuilder: (context, _, _) =>
                    _monogram(context, isLight, ink),
              )
            : _monogram(context, isLight, ink);

        return SizedBox.square(
          dimension: size,
          child: DecoratedBox(
            decoration: BoxDecoration(
              shape: radius == null ? BoxShape.circle : BoxShape.rectangle,
              borderRadius: radius == null
                  ? null
                  : BorderRadius.circular(radius),
              border: Border.all(color: borderColor, width: borderWidth),
            ),
            child: Padding(
              padding: EdgeInsets.all(borderWidth),
              child: radius == null
                  ? ClipOval(child: content)
                  : ClipRRect(
                      borderRadius: BorderRadius.circular(
                        (radius - borderWidth).clamp(0.0, radius),
                      ),
                      child: content,
                    ),
            ),
          ),
        );
      },
    );
  }

  Widget _monogram(BuildContext context, bool isLight, Color ink) {
    final int idx = _paletteIndex(cardId.isEmpty ? displayName : cardId);
    final (Color top, Color bottom) = adaptiveMonogram
        ? _adaptivePalette(context, idx)
        : isLight
        ? _lightPalettes[idx]
        : _darkPalettes[idx];
    final foreground = adaptiveMonogram
        ? LunaColors.onFill(Color.lerp(top, bottom, .5)!)
        : ink.withValues(alpha: isLight ? 0.86 : 0.94);
    final String initial = _initialOf(displayName);
    return DecoratedBox(
      decoration: BoxDecoration(
        gradient: LinearGradient(
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
          colors: <Color>[top, bottom],
        ),
      ),
      child: Center(
        child: Text(
          initial,
          maxLines: 1,
          style: TextStyle(
            color: foreground,
            fontSize: size * 0.42,
            fontWeight: FontWeight.w700,
            height: 1.0,
          ),
        ),
      ),
    );
  }

  (Color, Color) _adaptivePalette(BuildContext context, int index) {
    final scheme = Theme.of(context).colorScheme;
    final surface = LunaBackdropStyle.solidColorOf(context) ?? scheme.surface;
    final tint = .12 + index * .022;
    return (
      Color.alphaBlend(scheme.primary.withValues(alpha: tint), surface),
      Color.alphaBlend(scheme.primary.withValues(alpha: tint + .06), surface),
    );
  }
}
