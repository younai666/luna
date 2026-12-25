import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_glass_text_editor.dart';

abstract final class LunaCharacterCardTransfer {
  static const _media = MethodChannel('com.luna.luna/media');

  static Future<void> export(BuildContext context) async {
    await _run(context, () async {
      final cards = LunaRustBridge.personaLibrary.value.cards;
      final selection =
          await showLunaGlassPopup<
            ({List<CharacterCardDto> cards, bool archive})
          >(
            context,
            builder: (dialog) => LunaGlassDialog(
              title: '角色卡导出',
              confirmLabel: '导出全部',
              onConfirm: () =>
                  Navigator.pop(dialog, (cards: cards, archive: true)),
              body: _CardList(
                count: cards.length,
                row: (index) {
                  final card = cards[index];
                  return LunaSettingsRow(
                    title: card.name,
                    icon: (_) => _avatar(card, size: 24),
                    onTap: () =>
                        Navigator.pop(dialog, (cards: [card], archive: false)),
                  );
                },
              ),
            ),
          );
      if (selection == null || !context.mounted) return;
      await _exportCards(
        context,
        selection.cards,
        archive: selection.archive,
      );
    });
  }

  static Future<void> exportSingle(
    BuildContext context,
    CharacterCardDto card,
  ) => _run(
    context,
    () => _exportCards(context, <CharacterCardDto>[card], archive: false),
  );

  static Future<void> _exportCards(
    BuildContext context,
    List<CharacterCardDto> cards, {
    required bool archive,
  }) async {
    final sources = <CharacterCardExportSourceDto>[];
    for (final card in cards) {
      final trimmedName = card.name.trim();
      final initial = trimmedName.isEmpty
          ? 'L'
          : trimmedName.characters.first.toUpperCase();
      final artwork = await _media.invokeMethod<Uint8List>(
        'prepareCharacterCardArtwork',
        {'path': card.avatarPath, 'initial': initial},
      );
      sources.add(CharacterCardExportSourceDto(card: card, artwork: artwork!));
    }
    final artifact = await exportCharacterCards(
      cards: sources,
      archive: archive,
    );
    if (!context.mounted) return;
    final saved = await _media.invokeMethod<bool>('saveCharacterCardFile', {
      'name': artifact.name,
      'mimeType': artifact.mimeType,
      'bytes': artifact.bytes,
    });
    if (saved == true && context.mounted) {
      showLunaToast(context, '角色卡已导出');
    }
  }

  static Future<void> import(BuildContext context) async {
    await _run(context, () async {
      final path = await _media.invokeMethod<String>('pickCharacterCardFile');
      if (path == null) return;
      final List<CharacterCardImportDto> cards;
      try {
        cards = await previewCharacterCardImport(path: path);
      } finally {
        await File(path).delete();
      }
      if (!context.mounted) return;
      final single = cards.length == 1 ? cards.single : null;
      final confirmed = await showLunaGlassPopup<bool>(
        context,
        builder: (dialog) => LunaGlassDialog(
          title: single == null ? '导入 ${cards.length} 张角色卡' : '角色卡导入',
          confirmLabel: '确认导入',
          onConfirm: () => Navigator.pop(dialog, true),
          body: single == null
              ? _CardList(
                  count: cards.length,
                  row: (index) => _ImportCard(cards[index]),
                )
              : _ImportCard(single),
        ),
      );
      if (confirmed != true) return;
      await LunaRustBridge.importCharacterCardEntries(cards);
      if (context.mounted) showLunaToast(context, '已导入 ${cards.length} 张角色卡');
    });
  }

  static Future<void> _run(
    BuildContext context,
    Future<void> Function() transfer,
  ) async {
    await LunaRustBridge.ensureInitialized();
    if (!context.mounted) return;
    if (!LunaRustBridge.hasNativeEngine) {
      showLunaToast(context, '本地角色库尚未就绪', isError: true);
      return;
    }
    try {
      await transfer();
    } on String catch (error) {
      if (context.mounted) showLunaToast(context, error, isError: true);
    } on PlatformException catch (error) {
      if (context.mounted) {
        showLunaToast(context, error.message!, isError: true);
      }
    } on FileSystemException {
      if (context.mounted) {
        showLunaToast(context, '无法清理角色卡临时文件', isError: true);
      }
    }
  }
}

LunaCharacterAvatar _avatar(CharacterCardDto card, {required double size}) =>
    LunaCharacterAvatar(
      cardId: card.id,
      displayName: card.name,
      avatarPath: card.avatarPath,
      size: size,
    );

class _ImportCard extends StatelessWidget {
  const _ImportCard(this.imported);

  final CharacterCardImportDto imported;

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final Color subtitleColor = isStandard
        ? scheme.onSurfaceVariant
        : ink.withValues(alpha: .72);
    final card = imported.card;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 7),
      child: Row(
        spacing: 12,
        children: [
          if (imported.avatarPng.isEmpty)
            _avatar(card, size: 44)
          else
            ClipOval(
              child: Image.memory(
                imported.avatarPng,
                width: 44,
                height: 44,
                cacheWidth: 132,
                fit: BoxFit.cover,
              ),
            ),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  card.name,
                  style: TextStyle(
                    color: ink,
                    fontSize: 15,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                if (card.description.isNotEmpty)
                  Text(
                    card.description,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(color: subtitleColor, fontSize: 13),
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _CardList extends StatelessWidget {
  const _CardList({required this.count, required this.row});

  final int count;
  final Widget Function(int) row;

  @override
  Widget build(BuildContext context) => ConstrainedBox(
    constraints: const BoxConstraints(maxHeight: 292),
    child: ListView.separated(
      primary: false,
      padding: EdgeInsets.zero,
      shrinkWrap: true,
      itemCount: count,
      itemBuilder: (_, index) => row(index),
      separatorBuilder: (_, _) => const LunaGlassCardDivider(),
    ),
  );
}
