import 'package:flutter/material.dart';

import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_surface.dart';

Future<bool> showLunaDestructiveConfirmation(
  BuildContext context, {
  required String title,
  required String confirmLabel,
  String? message,
}) async {
  final confirmed = await showLunaGlassPopup<bool>(
    context,
    builder: (context) {
      final bool isStandard = LunaSurface.isStandardOf(context);
      final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
      final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
      final Color messageColor = isStandard
          ? scheme.onSurfaceVariant
          : foreground.withValues(alpha: .74);
      final Color cancelFill = LunaSurface.fieldFillOf(
        context,
        glassAlpha: .11,
      );
      final Color dangerFill = isStandard
          ? scheme.errorContainer
          : const Color(0x50C96873);
      final Color dangerInk = isStandard ? scheme.onErrorContainer : foreground;

      return Dialog(
        backgroundColor: Colors.transparent,
        elevation: 0,
        insetPadding: const EdgeInsets.symmetric(horizontal: 26, vertical: 24),
        constraints: const BoxConstraints(maxWidth: 344),
        child: LunaSurface.floatingPanel(
          context,
          rimIntensity: .60,
          padding: const EdgeInsets.fromLTRB(22, 20, 22, 16),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Semantics(
                header: true,
                child: Text(
                  title,
                  style: TextStyle(
                    color: foreground,
                    fontSize: 17.5,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
              if (message != null) ...[
                const SizedBox(height: 8),
                Text(
                  message,
                  style: TextStyle(
                    color: messageColor,
                    fontSize: 14.2,
                    height: 1.45,
                  ),
                ),
              ],
              const SizedBox(height: 18),
              Wrap(
                alignment: WrapAlignment.end,
                spacing: 8,
                runSpacing: 6,
                children: [
                  LunaDialogPillButton(
                    label: '取消',
                    fill: cancelFill,
                    foreground: foreground,
                    onPressed: () => Navigator.pop(context, false),
                  ),
                  LunaDialogPillButton(
                    label: confirmLabel,
                    fill: dangerFill,
                    foreground: dangerInk,
                    onPressed: () => Navigator.pop(context, true),
                  ),
                ],
              ),
            ],
          ),
        ),
      );
    },
  );
  return confirmed == true;
}
