import 'package:flutter/material.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_action_capsule.dart';

Widget buildLunaTextMenu(
  BuildContext context,
  EditableTextState editable, {
  VoidCallback? onClear,
}) {
  const cause = SelectionChangedCause.toolbar;
  final hasText = editable.textEditingValue.text.isNotEmpty;
  final anchors = editable.contextMenuAnchors;
  final actions = <({String label, Key? key, VoidCallback onTap})>[
    if (hasText && !editable.widget.obscureText)
      (
        label: '复制',
        key: null,
        onTap: () {
          if (editable.textEditingValue.selection.isCollapsed) {
            editable.selectAll(cause);
          }
          editable.copySelection(cause);
        },
      ),
    if (!editable.widget.readOnly)
      (label: '粘贴', key: null, onTap: () => editable.pasteText(cause)),
    if (hasText)
      (label: '全选', key: null, onTap: () => editable.selectAll(cause)),
    if (onClear != null)
      (
        label: '清空',
        key: null,
        onTap: () {
          editable.hideToolbar();
          onClear();
        },
      ),
  ];
  if (actions.isEmpty) return const SizedBox.shrink();
  // The root selection overlay does not inherit the field's backdrop or local
  // chat Monet theme scope.
  final backdrop = editable.context
      .getInheritedWidgetOfExactType<LunaBackdropStyle>();
  final LunaResolvedTheme? scopedTheme = editable.context
      .getInheritedWidgetOfExactType<LunaThemeScope>()
      ?.resolved;
  final Widget menu = LunaBackdropStyle(
    solidColor: backdrop?.solidColor,
    adaptiveGlass: backdrop?.adaptiveGlass ?? true,
    child: TextFieldTapRegion(
      child: SizedBox.expand(
        child: Stack(
          children: [
            LunaActionCapsule(anchor: anchors.primaryAnchor, actions: actions),
          ],
        ),
      ),
    ),
  );
  if (scopedTheme == null) return menu;
  return LunaThemeScope(
    resolved: scopedTheme,
    child: prism.Theme(data: scopedTheme.prismTheme, child: menu),
  );
}
