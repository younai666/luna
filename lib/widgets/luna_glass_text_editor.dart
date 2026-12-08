import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_text_menu.dart';

Future<String?> showLunaGlassTextEditor(
  BuildContext context, {
  required String title,
  required String initialText,
  required int limit,
  int maxLines = 1,
  bool allowEmpty = true,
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
            confirmLabel: '保存',
            confirmKey: confirmKey,
            onConfirm: allowEmpty || input.text.trim().isNotEmpty
                ? () => Navigator.pop(context, input.text.trim())
                : null,
            body: TextField(
              key: fieldKey,
              controller: controller,
              autofocus: true,
              contextMenuBuilder: buildLunaTextMenu,
              keyboardType: maxLines == 1
                  ? TextInputType.text
                  : TextInputType.multiline,
              minLines: 1,
              maxLines: maxLines,
              inputFormatters: [LengthLimitingTextInputFormatter(limit)],
              style: TextStyle(color: ink, fontSize: 15.5, height: 1.4),
              decoration: InputDecoration(
                isDense: true,
                filled: true,
                fillColor: ink.withValues(alpha: .08),
                border: OutlineInputBorder(
                  borderSide: BorderSide.none,
                  borderRadius: BorderRadius.circular(15),
                ),
                contentPadding: const EdgeInsets.all(11),
              ),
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
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final accent = Theme.of(context).colorScheme.primary;
    return Dialog(
      backgroundColor: Colors.transparent,
      elevation: 0,
      constraints: const BoxConstraints(maxWidth: 340),
      insetPadding: const EdgeInsets.symmetric(horizontal: 26, vertical: 18),
      child: LiquidGlassCard(
        overlayStyle: LiquidGlassOverlayStyle.frosted,
        borderRadius: 26,
        frostStrength: .44,
        padding: const EdgeInsets.fromLTRB(20, 17, 20, 14),
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            spacing: 13,
            children: [
              Semantics(
                header: true,
                child: Text(
                  title,
                  style: TextStyle(
                    color: ink,
                    fontSize: 17,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
              ?body,
              Wrap(
                alignment: WrapAlignment.end,
                spacing: 8,
                children: [
                  TextButton(
                    style: _buttonStyle(ink.withValues(alpha: .09), ink),
                    onPressed: () => Navigator.of(context).pop(),
                    child: const Text('取消'),
                  ),
                  TextButton(
                    key: confirmKey,
                    style: _buttonStyle(
                      accent,
                      LunaColors.onFill(accent),
                      disabledInk: ink,
                    ),
                    onPressed: onConfirm,
                    child: Text(confirmLabel),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  ButtonStyle _buttonStyle(Color fill, Color ink, {Color? disabledInk}) =>
      TextButton.styleFrom(
        backgroundColor: fill,
        foregroundColor: ink,
        disabledBackgroundColor: disabledInk?.withValues(alpha: .08),
        disabledForegroundColor: disabledInk?.withValues(alpha: .56),
        minimumSize: const Size(64, 44),
        padding: const EdgeInsets.symmetric(horizontal: 17, vertical: 8),
        textStyle: const TextStyle(fontSize: 14, fontWeight: FontWeight.w600),
      );
}
