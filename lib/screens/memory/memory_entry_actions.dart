import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/memory/memory_editor_sheet.dart';
import 'package:luna/screens/memory/memory_style.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_glass_motion.dart';

typedef VaultChangeRunner =
    Future<bool> Function(
      String cardId,
      Future<CharacterMemoryVaultDto> Function() change, {
      required String failure,
      bool refresh,
    });

Future<void> performClearVault(
  BuildContext context, {
  required CharacterMemoryVaultDto vault,
  required VaultChangeRunner apply,
  required bool Function() stillValid,
}) async {
  final String name =
      LunaRustBridge.characterCard(vault.cardId)?.name ?? vault.cardName;
  final confirmed = await showLunaDestructiveConfirmation(
    context,
    title: '清空「$name」的记忆？',
    confirmLabel: '清空',
  );
  if (!confirmed || !stillValid()) return;
  await apply(
    vault.cardId,
    () => LunaRustBridge.wipeCharacterMemory(cardId: vault.cardId),
    failure: '无法清空角色记忆',
  );
}

Future<void> performRemoveBackground(
  BuildContext context, {
  required CharacterMemoryVaultDto vault,
  required RecentMemoryBackgroundDto background,
  required VaultChangeRunner apply,
  required bool Function() stillValid,
}) async {
  final confirmed = await showLunaDestructiveConfirmation(
    context,
    title: '删除这段语境？',
    confirmLabel: '删除',
  );
  if (!confirmed || !stillValid()) return;
  await apply(
    vault.cardId,
    () => LunaRustBridge.removeRecentMemoryBackground(
      cardId: vault.cardId,
      background: background,
    ),
    failure: '无法删除这段语境',
  );
}

Future<void> performMemoryRefresh(
  BuildContext context, {
  required CharacterMemoryVaultDto vault,
  required VaultChangeRunner apply,
}) async {
  bool overwriteManual = false;
  if (vault.manualImpression) {
    final choice = await showMemoryChoice<bool>(
      context,
      '核心印象已手动编辑',
      const {true: '重新生成核心印象', false: '仅整理记忆'},
    );
    if (choice == null || !context.mounted) return;
    overwriteManual = choice;
  }
  await apply(
    vault.cardId,
    () => LunaRustBridge.regenerateMemorySummary(
      cardId: vault.cardId,
      overwriteManualImpression: overwriteManual,
    ),
    failure: '无法刷新核心印象',
    refresh: true,
  );
}

Future<void> performEditImpression(
  BuildContext context, {
  required CharacterMemoryVaultDto vault,
  required VaultChangeRunner apply,
  required bool Function() stillValid,
}) async {
  final draft = await showLunaGlassPopup<MemoryEditResult>(
    context,
    builder: (_) => MemoryEditorDialog(
      title: '编辑核心印象',
      content: vault.summary,
      impressionLimit: vault.impressionLimit,
      manualImpression: vault.manualImpression,
    ),
  );
  if (draft == null || !stillValid()) return;
  if (draft.restoreAutoImpression) {
    await apply(
      vault.cardId,
      () => LunaRustBridge.regenerateMemorySummary(
        cardId: vault.cardId,
        overwriteManualImpression: true,
      ),
      failure: '无法恢复自动更新',
      refresh: true,
    );
    return;
  }
  await apply(
    vault.cardId,
    () => LunaRustBridge.saveMemorySummary(
      cardId: vault.cardId,
      summary: draft.content,
    ),
    failure: '无法保存核心印象',
  );
}

Future<void> performEditEntry(
  BuildContext context, {
  required CharacterMemoryVaultDto vault,
  required VaultChangeRunner apply,
  required bool Function() stillValid,
  MemoryEntryDto? entry,
}) async {
  NoteDetailDto? detail;
  if (entry != null && LunaRustBridge.hasMemoryStorage) {
    try {
      detail = await LunaRustBridge.loadMemoryDetail(
        cardId: vault.cardId,
        entryId: entry.id,
      );
    } catch (_) {
      if (context.mounted) showLunaToast(context, '无法读取记忆来源', isError: true);
      return;
    }
    if (!stillValid() || !context.mounted) return;
  }
  final draft = await showLunaGlassPopup<MemoryEditResult>(
    context,
    builder: (_) => MemoryEditorDialog(
      detail: detail,
      title: entry == null
          ? '新增记忆'
          : entry.pendingReview
          ? '待确认的变更'
          : '编辑记忆',
      content: entry?.editableContent ?? '',
      pinned: entry?.pinned ?? false,
      canRemove: entry != null,
      review: entry?.pendingReview ?? false,
    ),
  );
  if (draft == null || !stillValid() || !context.mounted) return;
  if (draft.remove && entry != null) {
    final confirmed = await showLunaDestructiveConfirmation(
      context,
      title: '删除这条记忆？',
      confirmLabel: '删除',
    );
    if (!confirmed || !stillValid()) return;
    await apply(
      vault.cardId,
      () => LunaRustBridge.removeMemoryEntry(
        cardId: vault.cardId,
        entryId: entry.id,
      ),
      failure: '无法删除记忆',
    );
    return;
  }
  if (entry != null &&
      detail != null &&
      draft.content == entry.editableContent) {
    final audienceChanged = detail.audience.any(
      (g) => g.allowed != draft.groups.contains(g.groupId),
    );
    if (audienceChanged) {
      final projection = detail.projection;
      if (projection == null) {
        if (context.mounted) showLunaToast(context, '群聊授权未保存', isError: true);
        return;
      }
      if (draft.pinned == entry.pinned) {
        await apply(
          vault.cardId,
          () => LunaRustBridge.updateMemoryAudience(
            cardId: vault.cardId,
            entryId: entry.id,
            projection: projection,
            groups: draft.groups,
          ),
          failure: '群聊授权未保存',
        );
        return;
      }
      try {
        await LunaRustBridge.updateMemoryAudience(
          cardId: vault.cardId,
          entryId: entry.id,
          projection: projection,
          groups: draft.groups,
        );
      } catch (_) {
        if (context.mounted) showLunaToast(context, '群聊授权未保存', isError: true);
        return;
      }
    } else if (draft.pinned == entry.pinned) {
      return;
    }
  }
  await apply(
    vault.cardId,
    () => LunaRustBridge.saveMemoryEntry(
      cardId: vault.cardId,
      entryId: entry?.id,
      content: draft.content,
      importance: entry?.importance ?? 4,
      pinned: draft.pinned,
    ),
    failure: '无法保存记忆',
  );
}

Future<void> performSetArchived(
  BuildContext context, {
  required CharacterMemoryVaultDto vault,
  required MemoryEntryDto entry,
  required bool archived,
  required VaultChangeRunner apply,
  required bool Function() stillValid,
}) async {
  if (!archived && LunaRustBridge.hasMemoryStorage) {
    try {
      final detail = await LunaRustBridge.loadMemoryDetail(
        cardId: vault.cardId,
        entryId: entry.id,
      );
      if (!stillValid() || !context.mounted) return;
      if (entry.pendingReview && detail.previous == null) {
        showLunaToast(context, '原记忆已变更，请重新检查', isError: true);
        return;
      }
      if (detail.previous case final old?) {
        final ok = await showLunaDestructiveConfirmation(
          context,
          title: '替换原记忆？',
          message: '原来：$old\n现在：${entry.content}',
          confirmLabel: '确认替换',
        );
        if (!ok || !stillValid()) return;
      }
    } catch (_) {
      if (context.mounted) showLunaToast(context, '请刷新记忆后重试', isError: true);
      return;
    }
  }
  HapticFeedback.selectionClick();
  await apply(
    vault.cardId,
    () => LunaRustBridge.setMemoryArchived(
      cardId: vault.cardId,
      entryId: entry.id,
      archived: archived,
    ),
    failure: archived ? '无法归档记忆' : '无法激活记忆',
  );
}
