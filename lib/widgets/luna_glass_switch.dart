import 'package:flutter/material.dart';
import 'package:luna/widgets/luna_surface.dart';

class LunaGlassSwitch extends StatelessWidget {
  const LunaGlassSwitch({
    super.key,
    required this.value,
    required this.onChanged,
    this.enabled = true,
    this.semanticsLabel,
  });

  final bool value;
  final ValueChanged<bool>? onChanged;
  final bool enabled;
  final String? semanticsLabel;

  @override
  Widget build(BuildContext context) {
    final bool active = enabled && onChanged != null;
    return LunaPrismSwitch(
      value: value,
      semanticLabel: semanticsLabel,
      onChanged: active ? onChanged : null,
    );
  }
}
