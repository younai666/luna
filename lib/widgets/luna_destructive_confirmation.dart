import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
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
      final bool isStandard =
          LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
      final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
      final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
      final Color messageColor = isStandard
          ? scheme.onSurfaceVariant
          : foreground.withValues(alpha: .74);
      final Color cancelFill = isStandard
          ? (scheme.brightness == Brightness.dark
                ? scheme.surfaceContainerHighest
                : scheme.surfaceContainerHigh)
          : foreground.withValues(alpha: .11);
      final Color dangerFill = isStandard
          ? scheme.errorContainer
          : const Color(0x50C96873);
      final Color dangerInk = isStandard
          ? scheme.onErrorContainer
          : foreground;

      final Widget content = Column(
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
              _DestructiveDialogAction(
                label: '取消',
                fill: cancelFill,
                foreground: foreground,
                onPressed: () => Navigator.pop(context, false),
              ),
              _DestructiveDialogAction(
                label: confirmLabel,
                fill: dangerFill,
                foreground: dangerInk,
                onPressed: () => Navigator.pop(context, true),
              ),
            ],
          ),
        ],
      );

      return Dialog(
        backgroundColor: Colors.transparent,
        elevation: 0,
        insetPadding: const EdgeInsets.symmetric(horizontal: 26, vertical: 24),
        constraints: const BoxConstraints(maxWidth: 344),
        child: isStandard
            ? LunaSurface(
                level: prism.SurfaceLevel.floatingOf(scheme),
                borderRadius: prism.AppCorner.xxl,
                borderSide: LunaSurface.floatingBorderSideOf(
                  context,
                  alwaysOnPureBlack: true,
                ),
                shadows: LunaSurface.floatingShadowsOf(
                  context,
                  prominent: true,
                ),
                padding: const EdgeInsets.fromLTRB(22, 20, 22, 16),
                child: content,
              )
            : LiquidGlassCard(
                overlayStyle: LiquidGlassOverlayStyle.frosted,
                borderRadius: 26,
                frostStrength: .44,
                rimIntensity: .60,
                padding: const EdgeInsets.fromLTRB(22, 20, 22, 16),
                child: content,
              ),
      );
    },
  );
  return confirmed == true;
}

class _DestructiveDialogAction extends StatelessWidget {
  const _DestructiveDialogAction({
    required this.label,
    required this.fill,
    required this.foreground,
    required this.onPressed,
  });

  final String label;
  final Color fill;
  final Color foreground;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      button: true,
      child: prism.PressSurface(
        fill: fill,
        shape: prism.AppShape.full,
        onPressed: () {
          HapticFeedback.selectionClick();
          onPressed();
        },
        child: ConstrainedBox(
          constraints: const BoxConstraints(minWidth: 68, minHeight: 42),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 10),
            child: Center(
              widthFactor: 1,
              child: Text(
                label,
                style: TextStyle(
                  color: foreground,
                  fontSize: 14,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
