import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

Future<String?> showLunaGlassTextEditor(
  BuildContext context, {
  required String title,
  required String initialText,
  required int limit,
  int maxLines = 1,
  bool allowEmpty = true,
  bool password = false,
  Widget? preview,
  ValueChanged<String>? onChanged,
  String confirmLabel = '保存',
  Key? fieldKey,
  Key? confirmKey,
}) async {
  final controller = TextEditingController(text: initialText);
  try {
    return await showLunaGlassPopup<String>(
      context,
      builder: (context) {
        final bool isStandard =
            LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
        final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
        final ink = LunaBackdropStyle.glassForegroundOf(context);
        final Color fieldFill = isStandard
            ? (scheme.brightness == Brightness.dark
                  ? scheme.surfaceContainerHighest
                  : scheme.surfaceContainerHigh)
            : ink.withValues(alpha: .08);
        final OutlineInputBorder idleBorder = OutlineInputBorder(
          borderSide: isStandard
              ? BorderSide(
                  color: scheme.outlineVariant.withValues(alpha: 0.45),
                  width: 0.8,
                )
              : BorderSide.none,
          borderRadius: BorderRadius.circular(prism.AppCorner.lg),
        );
        final OutlineInputBorder focusedBorder = OutlineInputBorder(
          borderSide: BorderSide(
            color: isStandard
                ? scheme.primary
                : Theme.of(context).colorScheme.primary.withValues(alpha: 0.85),
            width: 1.4,
          ),
          borderRadius: BorderRadius.circular(prism.AppCorner.lg),
        );
        return ValueListenableBuilder(
          valueListenable: controller,
          builder: (context, input, _) => LunaGlassDialog(
            title: title,
            confirmLabel: confirmLabel,
            confirmKey: confirmKey,
            onConfirm: allowEmpty || input.text.trim().isNotEmpty
                ? () => Navigator.pop(
                    context,
                    password ? controller.text : controller.text.trim(),
                  )
                : null,
            body: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (preview != null) ...[preview, const SizedBox(height: 10)],
                TextField(
                  key: fieldKey,
                  controller: controller,
                  onChanged: onChanged,
                  autofocus: true,
                  obscureText: password,
                  enableSuggestions: !password,
                  autocorrect: !password,
                  enableIMEPersonalizedLearning: !password,
                  contextMenuBuilder: password ? null : buildLunaTextMenu,
                  keyboardType: maxLines == 1
                      ? TextInputType.text
                      : TextInputType.multiline,
                  minLines: 1,
                  maxLines: maxLines,
                  inputFormatters: [LengthLimitingTextInputFormatter(limit)],
                  cursorColor: isStandard
                      ? scheme.primary
                      : Theme.of(context).colorScheme.primary,
                  style: TextStyle(color: ink, fontSize: 15.5, height: 1.4),
                  decoration: InputDecoration(
                    isDense: true,
                    filled: true,
                    fillColor: fieldFill,
                    border: idleBorder,
                    enabledBorder: idleBorder,
                    focusedBorder: focusedBorder,
                    contentPadding: const EdgeInsets.symmetric(
                      horizontal: 13,
                      vertical: 12,
                    ),
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  } finally {
    controller.dispose();
  }
}

class LunaGlassDialog extends StatelessWidget {
  const LunaGlassDialog({
    super.key,
    required this.title,
    required this.confirmLabel,
    required this.onConfirm,
    this.confirmKey,
    this.body,
  });

  final String title;
  final String confirmLabel;
  final VoidCallback? onConfirm;
  final Key? confirmKey;
  final Widget? body;

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final accent = isStandard
        ? scheme.primary
        : Theme.of(context).colorScheme.primary;
    final Color cancelFill = isStandard
        ? (scheme.brightness == Brightness.dark
              ? scheme.surfaceContainerHighest
              : scheme.surfaceContainerHigh)
        : ink.withValues(alpha: .09);
    final Color confirmFill = onConfirm != null
        ? accent
        : (isStandard
              ? scheme.onSurface.withValues(alpha: 0.10)
              : ink.withValues(alpha: .08));
    final Color confirmInk = onConfirm != null
        ? (isStandard ? scheme.onPrimary : LunaColors.onFill(accent))
        : (isStandard
              ? scheme.onSurfaceVariant.withValues(alpha: 0.56)
              : ink.withValues(alpha: .56));

    final Widget inner = SingleChildScrollView(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 14,
        children: [
          Semantics(
            header: true,
            child: Text(
              title,
              style: TextStyle(
                color: ink,
                fontSize: 17.5,
                fontWeight: FontWeight.w700,
              ),
            ),
          ),
          ?body,
          Wrap(
            alignment: WrapAlignment.end,
            spacing: 8,
            runSpacing: 6,
            children: [
              _LunaDialogPillButton(
                label: '取消',
                fill: cancelFill,
                foreground: ink,
                onPressed: () => Navigator.of(context).pop(),
              ),
              _LunaDialogPillButton(
                key: confirmKey,
                label: confirmLabel,
                fill: confirmFill,
                foreground: confirmInk,
                onPressed: onConfirm,
              ),
            ],
          ),
        ],
      ),
    );

    return Dialog(
      backgroundColor: Colors.transparent,
      elevation: 0,
      constraints: const BoxConstraints(maxWidth: 344),
      insetPadding: const EdgeInsets.symmetric(horizontal: 24, vertical: 18),
      child: isStandard
          ? LunaSurface(
              level: prism.SurfaceLevel.floatingOf(scheme),
              borderRadius: prism.AppCorner.xxl,
              borderSide: LunaSurface.floatingBorderSideOf(
                context,
                alwaysOnPureBlack: true,
              ),
              shadows: LunaSurface.floatingShadowsOf(context, prominent: true),
              padding: const EdgeInsets.fromLTRB(22, 20, 22, 16),
              child: inner,
            )
          : LiquidGlassCard(
              overlayStyle: LiquidGlassOverlayStyle.frosted,
              borderRadius: 26,
              frostStrength: .44,
              padding: const EdgeInsets.fromLTRB(20, 17, 20, 14),
              child: inner,
            ),
    );
  }
}

class _LunaDialogPillButton extends StatelessWidget {
  const _LunaDialogPillButton({
    super.key,
    required this.label,
    required this.fill,
    required this.foreground,
    required this.onPressed,
  });

  final String label;
  final Color fill;
  final Color foreground;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      button: true,
      enabled: onPressed != null,
      child: prism.PressSurface(
        fill: fill,
        shape: prism.AppShape.full,
        inert: onPressed == null,
        showsHover: onPressed != null,
        onPressed: onPressed == null
            ? null
            : () {
                HapticFeedback.selectionClick();
                onPressed!();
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
