import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/screens/luna_character_card_transfer.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/src/rust/api/backup.dart';
import 'package:luna/widgets/luna_choices.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_glass_text_editor.dart';
import 'package:luna/widgets/luna_icons.dart';

const _files = MethodChannel('com.luna.luna/backup');

enum _Transfer { backup, restore, exportCard, importCard }

Future<void> showLunaTransfer(
  BuildContext context, {
  VoidCallback? onActionStarted,
}) async {
  final action = await showLunaChoices<_Transfer>(context, [
    (_Transfer.backup, '本地加密备份', (c) => LunaGlyph.upArrow(color: c)),
    (_Transfer.restore, '恢复备份', (c) => LunaGlyph.downArrow(color: c)),
    (_Transfer.exportCard, '角色卡导出', (c) => LunaGlyph.upArrow(color: c)),
    (_Transfer.importCard, '角色卡导入', (c) => LunaGlyph.downArrow(color: c)),
  ]);
  if (action == null || !context.mounted) return;
  onActionStarted?.call();
  if (action == _Transfer.exportCard) {
    return LunaCharacterCardTransfer.export(context);
  }
  if (action == _Transfer.importCard) {
    return LunaCharacterCardTransfer.import(context);
  }
  final importing = action == _Transfer.restore;
  Future<String?> ask(String title) => showLunaGlassTextEditor(
    context,
    title: title,
    initialText: '',
    limit: 128,
    allowEmpty: false,
    password: true,
    confirmLabel: '继续',
  );
  try {
    if (importing && await _files.invokeMethod<bool>('open') != true) return;
    if (!context.mounted) return;
    final password = await ask(importing ? '输入备份密码' : '设置备份密码（至少 8 位）');
    if (password == null || !context.mounted) return;
    if (password.runes.length < 8) {
      return showLunaToast(context, '密码至少需要 8 个字符', isError: true);
    }
    if (!importing) {
      final second = await ask('再次输入备份密码');
      if (second == null || !context.mounted) return;
      if (second != password) {
        return showLunaToast(context, '两次输入的密码不一致', isError: true);
      }
      await LunaChatStorage.flushForBackup();
    }
    final preview = await prepareLocalBackup(
      password: password,
      importing: importing,
    );
    if (!context.mounted) return;
    if (importing) {
      final confirmed = await showLunaDestructiveConfirmation(
        context,
        title: '替换本机数据？',
        message: '$preview\n现有数据将被覆盖。恢复后需重新绑定密钥，主动消息默认关闭。Luna 将退出，请重新打开。',
        confirmLabel: '恢复并退出',
      );
      if (confirmed && context.mounted) {
        await _files.invokeMethod<void>('install');
      }
    } else if (await _files.invokeMethod<bool>('create') == true &&
        context.mounted) {
      showLunaToast(context, '已加密备份，不含 API 密钥');
    }
  } catch (error) {
    if (context.mounted) {
      showLunaToast(
        context,
        error is PlatformException
            ? (error.message ?? '无法读写文件')
            : importing
            ? '恢复失败，请检查密码与备份版本'
            : '备份未完成，请检查存储空间',
        isError: true,
      );
    }
  } finally {
    try {
      await _files.invokeMethod<void>('discard');
    } on PlatformException {
      if (context.mounted) showLunaToast(context, '未能清理临时文件', isError: true);
    }
  }
}
