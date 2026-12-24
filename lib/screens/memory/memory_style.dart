import 'package:flutter/material.dart';

import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_surface.dart';

String memoryLocalDay() =>
    LunaRustBridge.formatDeviceLocalTime(DateTime.now()).substring(0, 10);

String memoryImpressionCount(String text, int limit) =>
    '${text.trim().runes.length} / $limit 字';

Color memoryMuted(BuildContext context) {
  if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
      LunaThemeScope.maybeOf(context) != null) {
    return prism.Theme.of(context).colorScheme.onSurfaceVariant;
  }
  return LunaBackdropStyle.glassForegroundOf(context).withAlpha(0xA8);
}

Color memoryCanvasMuted(BuildContext context) {
  if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
      LunaThemeScope.maybeOf(context) != null &&
      !LunaBackdropStyle.hasWallpaperOf(context)) {
    return prism.Theme.of(context).colorScheme.onSurfaceVariant;
  }
  return LunaBackdropStyle.pageForegroundOf(context).withValues(alpha: 0.72);
}

TextStyle memorySectionStyle(BuildContext context) => TextStyle(
  color: LunaBackdropStyle.glassForegroundOf(context),
  fontSize: 16,
  fontWeight: FontWeight.w600,
);

TextStyle memoryCanvasSectionStyle(BuildContext context) => TextStyle(
  color: LunaBackdropStyle.pageForegroundOf(context),
  fontSize: 16,
  fontWeight: FontWeight.w600,
);

TextStyle memoryBodyStyle(BuildContext context) => TextStyle(
  color: LunaBackdropStyle.glassForegroundOf(context),
  fontSize: 15,
  height: 1.55,
);

Widget memoryDialog(BuildContext context, Widget content) => Dialog(
  backgroundColor: Colors.transparent,
  insetPadding: const EdgeInsets.symmetric(horizontal: 18, vertical: 12),
  constraints: const BoxConstraints(maxWidth: 460),
  child: LunaSurface.floatingPanel(
    context,
    glassRadius: 24,
    child: content,
  ),
);

Widget memoryActionButton(
  BuildContext context,
  String label,
  VoidCallback? tap, {
  bool primary = false,
  bool destructive = false,
  Key? key,
}) {
  final bool isStandard = LunaSurface.isStandardOf(context);
  final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
  final Color ink = LunaBackdropStyle.glassForegroundOf(context);
  final Color accent = LunaSurface.accentOf(context);
  final Color fill = tap == null
      ? (isStandard
            ? scheme.onSurface.withValues(alpha: 0.08)
            : ink.withValues(alpha: 0.05))
      : destructive
      ? (isStandard ? scheme.errorContainer : ink.withValues(alpha: 0.08))
      : primary
      ? (isStandard ? accent : ink.withValues(alpha: 0.16))
      : (isStandard
            ? LunaSurface.fieldFillOf(context)
            : ink.withValues(alpha: 0.06));
  final Color textColor = tap == null
      ? memoryMuted(context).withValues(alpha: 0.55)
      : destructive
      ? (isStandard ? scheme.onErrorContainer : lunaSettingsErrorColor(context))
      : primary
      ? (isStandard ? LunaSurface.onAccentOf(context) : ink)
      : ink;
  return prism.PressSurface(
    key: key,
    fill: fill,
    shape: prism.AppShape.full,
    inert: tap == null,
    showsHover: tap != null,
    padding: const EdgeInsets.symmetric(horizontal: 15, vertical: 10),
    onPressed: tap,
    child: Text(
      label,
      style: TextStyle(
        fontSize: 14,
        fontWeight: FontWeight.w600,
        color: textColor,
      ),
    ),
  );
}

Future<T?> showMemoryChoice<T>(
  BuildContext context,
  String title,
  Map<T, String> options,
) => showLunaGlassPopup<T>(
  context,
  builder: (ctx) => memoryDialog(
    ctx,
    SingleChildScrollView(
      padding: const EdgeInsets.all(20),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(title, style: memorySectionStyle(ctx)),
          for (final entry in options.entries)
            Padding(
              padding: const EdgeInsets.only(top: 12),
              child: memoryActionButton(
                ctx,
                entry.value,
                () => Navigator.pop(ctx, entry.key),
              ),
            ),
        ],
      ),
    ),
  ),
);
