import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_sticker_library.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_sticker_grid.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_wallpaper_availability.dart';

class LunaSharedStickers {
  const LunaSharedStickers._();

  static const _channel = MethodChannel('com.luna.luna/media');

  static void listen(VoidCallback? callback) {
    _channel.setMethodCallHandler(
      callback == null
          ? null
          : (call) async {
              if (call.method == 'sharedStickersAvailable') callback();
            },
    );
  }

  static Future<int?> pending() =>
      _channel.invokeMethod<int>('pendingSharedStickers');

  static Future<void> showDestination(
    BuildContext context, {
    required int id,
    required Color canvas,
    required String wallpaper,
  }) async {
    try {
      final target = await showLunaGlassPopup<LunaStickerLibrary>(
        context,
        requestFocus: false,
        builder: (popup) => Padding(
          padding: const EdgeInsets.symmetric(horizontal: 24),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 340),
            child: LunaWallpaperAvailability(
              path: wallpaper,
              builder: (surfaceContext, existing) {
                final prism.ColorScheme scheme = prism.Theme.of(
                  surfaceContext,
                ).colorScheme;
                return LunaBackdropStyle(
                  solidColor: existing == null ? canvas : null,
                  child: LunaSurface(
                    level: prism.SurfaceLevel.floatingOf(scheme),
                    borderRadius: prism.AppCorner.xxl,
                    borderSide: LunaSurface.floatingBorderSideOf(
                      surfaceContext,
                      alwaysOnPureBlack: true,
                    ),
                    shadows: LunaSurface.floatingShadowsOf(
                      surfaceContext,
                      prominent: true,
                    ),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        LunaSettingsRow(
                          icon: (color) =>
                              LunaGlyph.sticker(size: 20, color: color),
                          title: '存到我的表情',
                          showChevron: false,
                          onTap: () =>
                              Navigator.of(popup).pop(LunaStickerLibrary.user),
                        ),
                        const LunaGlassCardDivider(indent: 52),
                        LunaSettingsRow(
                          icon: (color) =>
                              LunaGlyph.album(size: 20, color: color),
                          title: '存到表情集',
                          showChevron: false,
                          onTap: () =>
                              Navigator.of(popup).pop(LunaStickerLibrary.ai),
                        ),
                      ],
                    ),
                  ),
                );
              },
            ),
          ),
        ),
      );
      if (target != null && context.mounted) {
        await runLunaStickerImport(
          context,
          () => target.importShared(id),
          confirm: true,
        );
      }
    } finally {
      await _channel.invokeMethod<void>('dismissSharedStickers', {
        'shareId': id,
      });
    }
  }
}
