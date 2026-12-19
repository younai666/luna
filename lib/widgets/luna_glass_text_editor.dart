import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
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
        final ink = LunaBackdropStyle.glassForegroundOf(context);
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
                  cursorColor: LunaSurface.accentOf(context),
                  style: TextStyle(color: ink, fontSize: 15.5, height: 1.4),
                  decoration: LunaSurface.inputDecoration(context),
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
    final bool isStandard = LunaSurface.isStandardOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final accent = LunaSurface.accentOf(context);
    final Color cancelFill = LunaSurface.fieldFillOf(context, glassAlpha: .09);
    final Color confirmFill = onConfirm != null
        ? accent
        : (isStandard
              ? scheme.onSurface.withValues(alpha: 0.10)
              : ink.withValues(alpha: .08));
    final Color confirmInk = onConfirm != null
        ? LunaSurface.onAccentOf(context)
        : (isStandard
              ? scheme.onSurfaceVariant.withValues(alpha: 0.56)
              : ink.withValues(alpha: .56));

    return Dialog(
      backgroundColor: Colors.transparent,
      elevation: 0,
      constraints: const BoxConstraints(maxWidth: 344),
      insetPadding: const EdgeInsets.symmetric(horizontal: 24, vertical: 18),
      child: LunaSurface.floatingPanel(
        context,
        padding: isStandard
            ? const EdgeInsets.fromLTRB(22, 20, 22, 16)
            : const EdgeInsets.fromLTRB(20, 17, 20, 14),
        child: SingleChildScrollView(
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
                  LunaDialogPillButton(
                    label: '取消',
                    fill: cancelFill,
                    foreground: ink,
                    onPressed: () => Navigator.of(context).pop(),
                  ),
                  LunaDialogPillButton(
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
        ),
      ),
    );
  }
}
