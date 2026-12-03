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
  });

  final String cardId;
  final String displayName;
  final String avatarPath;
  final double size;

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
                errorBuilder: (_, _, _) => _monogram(isLight, ink),
              )
            : _monogram(isLight, ink);

        return SizedBox.square(
          dimension: size,
          child: DecoratedBox(
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              border: Border.all(color: borderColor, width: 0.75),
            ),
            child: Padding(
              padding: const EdgeInsets.all(0.75),
              child: ClipOval(child: content),
            ),
          ),
        );
      },
    );
  }

  Widget _monogram(bool isLight, Color ink) {
    final int idx = _paletteIndex(cardId.isEmpty ? displayName : cardId);
    final (Color top, Color bottom) =
        isLight ? _lightPalettes[idx] : _darkPalettes[idx];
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
            color: ink.withValues(alpha: isLight ? 0.86 : 0.94),
            fontSize: size * 0.42,
            fontWeight: FontWeight.w700,
            height: 1.0,
          ),
        ),
      ),
    );
  }
}
