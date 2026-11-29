import 'package:flutter/material.dart';

import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';

Future<bool> showLunaDestructiveConfirmation(
  BuildContext context, {
  required String title,
  required String confirmLabel,
}) async {
  final confirmed = await showDialog<bool>(
    context: context,
    barrierColor: const Color(0xB8000000),
    builder: (context) => Dialog(
      backgroundColor: Colors.transparent,
      elevation: 0,
      insetPadding: const EdgeInsets.symmetric(horizontal: 28, vertical: 24),
      constraints: const BoxConstraints(maxWidth: 340),
      child: LiquidGlassCard(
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
                style: const TextStyle(
                  color: LunaColors.pureWhite,
                  fontSize: 17,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
            const SizedBox(height: 16),
            Wrap(
              alignment: WrapAlignment.end,
              spacing: 8,
              runSpacing: 6,
              children: [
                TextButton(
                  style: _actionStyle(const Color(0x1AFFFFFF)),
                  onPressed: () => Navigator.pop(context, false),
                  child: const Text('取消'),
                ),
                TextButton(
                  style: _actionStyle(const Color(0x50C96873)),
                  onPressed: () => Navigator.pop(context, true),
                  child: Text(confirmLabel),
                ),
              ],
            ),
          ],
        ),
      ),
    ),
  );
  return confirmed == true;
}

ButtonStyle _actionStyle(Color fill) => TextButton.styleFrom(
  backgroundColor: fill,
  foregroundColor: LunaColors.pureWhite,
  minimumSize: const Size(64, 44),
  padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 8),
  textStyle: const TextStyle(fontSize: 14, fontWeight: FontWeight.w600),
);
