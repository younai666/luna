import 'package:flutter/material.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_surface.dart';

typedef LunaChoice<T> = (T, String, Widget Function(Color));

Future<T?> showLunaChoices<T>(
  BuildContext context,
  List<LunaChoice<T>> choices, {
  String? title,
}) => showLunaPrismSnapSheet<T>(
  context: context,
  minContentHeight: (76 + choices.length * 58.0 + (title == null ? 0 : 40))
      .clamp(180, 520),
  builder: (sheet, _) => LunaPrismSheetContent(
    child: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (title != null)
          Semantics(
            header: true,
            child: Text(
              title,
              style: Theme.of(sheet).textTheme.titleMedium
                  ?.copyWith(color: LunaBackdropStyle.glassForegroundOf(sheet)),
            ),
          ),
        for (final (value, label, icon) in choices)
          LunaSettingsRow(
            title: label,
            icon: icon,
            showChevron: false,
            onTap: () => Navigator.pop(sheet, value),
          ),
      ],
    ),
  ),
);
