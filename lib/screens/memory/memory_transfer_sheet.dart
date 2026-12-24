import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/memory/memory_import_panel.dart';
import 'package:luna/screens/memory/memory_style.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_glass_motion.dart';

enum MemoryAction { add, load, save, undo }

const _files = MethodChannel('com.luna.luna/media');

Future<void> runMemoryTransfer(
  BuildContext context, {
  required MemoryAction action,
  required CharacterMemoryVaultDto vault,
  required Future<void> Function(
    Future<CharacterMemoryVaultDto> Function() change, {
    required String failure,
  })
  applyChange,
}) async {
  final id = vault.cardId;
  try {
    if (action == MemoryAction.save) {
      final plain = await showMemoryChoice<bool>(context, '导出记忆', {
        false: 'JSON',
        true: 'TXT',
      });
      if (plain == null || !context.mounted) return;
      final day = memoryLocalDay();
      final text = await exportMemories(
        cardId: id,
        plain: plain,
        today: day,
      );
      if (!context.mounted) return;
      final ok = await _files.invokeMethod<bool>('saveCharacterCardFile', {
        'name': 'Luna-$day.${plain ? 'txt' : 'json'}',
        'mimeType': plain ? 'text/plain' : 'application/json',
        'bytes': utf8.encode(text),
      });
      if (context.mounted && ok == true) showLunaToast(context, '已导出记忆');
      return;
    }
    late Future<int> Function() write;
    if (action == MemoryAction.undo) {
      final batches = await memoryBatches(cardId: id);
      if (!context.mounted) return;
      if (batches.isEmpty) {
        showLunaToast(context, '暂无可撤销的导入');
        return;
      }
      final batch = await showMemoryChoice(context, '撤销导入', {
        for (final b in batches)
          b: '${DateTime.fromMillisecondsSinceEpoch(b.imported.toInt()).toString().substring(0, 16)} · ${b.count} 条',
      });
      if (batch == null || !context.mounted) return;
      if (!await showLunaDestructiveConfirmation(
        context,
        title: '撤销这次导入？',
        message: '已修改或被后续聊天确认的记忆会保留。',
        confirmLabel: '撤销',
      )) {
        return;
      }
      write = () => undoMemoryBatch(cardId: id, batch: batch.id);
    } else {
      final entries = await showLunaGlassPopup<List<PortableMemory>>(
        context,
        builder: (_) => MemoryImportPanel(vault),
      );
      if (entries == null || entries.isEmpty || !context.mounted) return;
      write = () => importMemories(
        cardId: id,
        entries: entries,
        today: memoryLocalDay(),
      );
    }
    if (!context.mounted) return;
    await applyChange(() async {
      final count = await write();
      final next = await LunaRustBridge.loadMemoryVault(cardId: id);
      if (context.mounted) {
        showLunaToast(
          context,
          '已${action == MemoryAction.undo ? '撤销' : '导入'} $count 条记忆',
        );
      }
      return next;
    }, failure: '记忆操作失败');
  } catch (e) {
    if (context.mounted) {
      showLunaToast(context, e is String ? e : '无法完成记忆操作', isError: true);
    }
  }
}
