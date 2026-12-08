import 'package:flutter/material.dart';

import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_glass_motion.dart';

Future<bool> showLunaDestructiveConfirmation(
  BuildContext context, {
  required String title,
  required String confirmLabel,
  String? message,
}) async {
  final confirmed = await showLunaGlassPopup<bool>(
    context,
    builder: (context) {
      final foreground = LunaBackdropStyle.glassForegroundOf(context);
      return Dialog(
        backgroundColor: Colors.transparent,
        elevation: 0,
        insetPadding: const EdgeInsets.symmetric(horizontal: 28, vertical: 24),
        constraints: const BoxConstraints(maxWidth: 340),
        child: LiquidGlassCard(
          overlayStyle: LiquidGlassOverlayStyle.frosted,
          borderRadius: 26,
          frostStrength: .44,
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
                    fontSize: 17,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              if (message != null) ...[
                const SizedBox(height: 8),
                Text(
                  message,
                  style: TextStyle(color: foreground.withValues(alpha: .72)),
                ),
              ],
              const SizedBox(height: 16),
              Wrap(
                alignment: WrapAlignment.end,
                spacing: 8,
                runSpacing: 6,
                children: [
                  TextButton(
                    style: _actionStyle(
                      foreground.withValues(alpha: .11),
                      foreground,
                    ),
                    onPressed: () => Navigator.pop(context, false),
                    child: const Text('取消'),
                  ),
                  TextButton(
                    style: _actionStyle(const Color(0x50C96873), foreground),
                    onPressed: () => Navigator.pop(context, true),
                    child: Text(confirmLabel),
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

ButtonStyle _actionStyle(Color fill, Color foreground) => TextButton.styleFrom(
  backgroundColor: fill,
  foregroundColor: foreground,
  minimumSize: const Size(64, 44),
  padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 8),
  textStyle: const TextStyle(fontSize: 14, fontWeight: FontWeight.w600),
);
