import 'package:flutter/material.dart';

import 'package:luna/screens/memory/memory_style.dart';
import 'package:luna/screens/memory/memory_transfer_sheet.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_liquid_droplet_button.dart';

class MemoryHeaderActions extends StatelessWidget {
  const MemoryHeaderActions({
    super.key,
    required this.addButtonKey,
    required this.moreMenuKey,
    required this.clearAllKey,
    required this.vault,
    required this.busy,
    required this.canClear,
    required this.onAddAction,
    required this.onUndoImport,
    required this.onClearAll,
  });

  final Key addButtonKey;
  final Key moreMenuKey;
  final Key clearAllKey;
  final CharacterMemoryVaultDto vault;
  final bool busy;
  final bool canClear;
  final ValueChanged<MemoryAction> onAddAction;
  final VoidCallback onUndoImport;
  final VoidCallback onClearAll;

  @override
  Widget build(BuildContext context) => IgnorePointer(
    ignoring: busy,
    child: Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        LunaLiquidDropletButton<MemoryAction>(
          buttonKey: addButtonKey,
          size: 44,
          rotateIconOnOpen: true,
          enabled: !busy,
          semanticsLabel: '新增记忆',
          iconBuilder: (_, color) => LunaGlyph.plus(size: 19, color: color),
          actionsBuilder: (_) => [
            LunaFluidMenuAction(
              value: MemoryAction.add,
              label: '新增记忆',
              icon: (color) => LunaGlyph.plus(color: color),
            ),
            LunaFluidMenuAction(
              value: MemoryAction.load,
              label: '导入记忆',
              icon: (color) => LunaGlyph.downArrow(color: color),
            ),
            LunaFluidMenuAction(
              value: MemoryAction.save,
              label: '导出记忆',
              icon: (color) => LunaGlyph.upArrow(color: color),
            ),
          ],
          onSelected: onAddAction,
        ),
        const SizedBox(width: 8),
        LunaLiquidDropletButton<bool>(
          buttonKey: moreMenuKey,
          size: 44,
          menuWidth: 184,
          rimIntensity: 0.70,
          rimAngleRad: 0.42,
          enabled: !busy,
          semanticsLabel: '更多记忆操作',
          iconBuilder: (ctx, color) =>
              LunaGlyph.more(color: busy ? memoryMuted(ctx) : color),
          actionsBuilder: (_) => <LunaFluidMenuAction<bool>>[
            LunaFluidMenuAction<bool>(
              value: false,
              label: '撤销导入',
              enabled: vault.entries.any((e) => e.id.startsWith('import:')),
              icon: (color) => LunaGlyph.refresh(color: color, size: 18),
            ),
            LunaFluidMenuAction<bool>(
              itemKey: clearAllKey,
              value: true,
              label: '清空此角色记忆',
              icon: (color) => LunaGlyph.trash(size: 17.5, color: color),
              destructive: true,
              enabled: canClear,
            ),
          ],
          onSelected: (clear) => clear ? onClearAll() : onUndoImport(),
        ),
      ],
    ),
  );
}
