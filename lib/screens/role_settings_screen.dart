import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/character_memory_screen.dart';
import 'package:luna/screens/customize_screen.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_page_route.dart';

Future<void> _open(BuildContext context, Widget page) {
  HapticFeedback.selectionClick();
  return Navigator.of(context)
      .push<void>(LunaGlassPageRoute<void>(builder: (_) => page));
}

/// Global handler hooks registered by the active chat session host so
/// `RoleSettingsScreen` and `PersonaCollectionScreen` can clear or clean up a
/// character's continuous chat stream cleanly from anywhere in the route stack.
class LunaRoleChatActions {
  LunaRoleChatActions._();

  static Future<void> Function(String cardId)? clearRoleChat;
  static Future<void> Function(String cardId)? deleteRoleChat;
}

class RoleSettingsScreen extends StatefulWidget {
  const RoleSettingsScreen({
    super.key,
    required this.cardId,
    this.onClearChat,
  });

  final String cardId;
  final Future<void> Function()? onClearChat;

  static const screenKey = Key('luna_role_settings');
  static const modelRowKey = Key('luna_role_settings_model');
  static const personaRowKey = Key('luna_role_settings_persona');
  static const memoryRowKey = Key('luna_role_settings_memory');
  static const clearChatButtonKey = Key('luna_role_settings_clear_chat');

  @override
  State<RoleSettingsScreen> createState() => _RoleSettingsScreenState();
}

class _RoleSettingsScreenState extends State<RoleSettingsScreen> {
  final _scroll = ScrollController();
  bool _clearing = false;

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  Future<void> _handleClearChat() async {
    if (_clearing) return;
    final String name = LunaRustBridge.displayNameFor(widget.cardId);
    final bool confirmed = await showLunaDestructiveConfirmation(
      context,
      title: '清空「$name」的聊天记录？',
      message: '将清空与该角色的聊天消息与本地图片，人设、模型和记忆会保留。',
      confirmLabel: '清空',
    );
    if (!confirmed || !mounted) return;
    setState(() => _clearing = true);
    try {
      final Future<void> Function()? custom = widget.onClearChat;
      if (custom != null) {
        await custom();
      } else {
        await LunaRoleChatActions.clearRoleChat?.call(widget.cardId);
      }
      if (mounted) {
        showLunaToast(context, '已清空聊天记录');
      }
    } catch (_) {
      if (mounted) {
        showLunaToast(context, '清空聊天记录失败', isError: true);
      }
    } finally {
      if (mounted) setState(() => _clearing = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final id = widget.cardId;
    return ValueListenableBuilder(
      valueListenable: LunaRustBridge.personaLibrary,
      builder: (context, library, _) {
        final card = LunaRustBridge.characterCard(id);
        return LunaSettingsPage(
          screenKey: RoleSettingsScreen.screenKey,
          controller: _scroll,
          adaptiveGlass: true,
          header: LunaGlassPageHeader(
            title: LunaRustBridge.displayNameFor(id),
            onBack: () => Navigator.maybePop(context),
          ),
          buildChildren: (context) {
            final bool isLight =
                LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light;
            final Color dangerColor = isLight
                ? const Color(0xFFB33857)
                : const Color(0xFFE98896);
            return [
              if (card != null) ...[
                LiquidGlassCard(
                  borderRadius: 26,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      ValueListenableBuilder<ProviderConfigDto>(
                        valueListenable: LunaRustBridge.textModelFor(id),
                        builder: (_, textCfg, _) => LunaSettingsRow(
                          rowKey: RoleSettingsScreen.modelRowKey,
                          icon: (color) =>
                              LunaGlyph.customize(size: 20, color: color),
                          title: '模型',
                          trailingText: textCfg.primaryModel.isEmpty
                              ? null
                              : textCfg.primaryModel,
                          onTap: () =>
                              _open(context, CustomizeScreen(cardId: id)),
                        ),
                      ),
                      const LunaGlassCardDivider(),
                      LunaSettingsRow(
                        rowKey: RoleSettingsScreen.personaRowKey,
                        icon: (color) =>
                            LunaGlyph.persona(size: 20, color: color),
                        title: '人设',
                        onTap: () => _open(context, PersonaScreen(cardId: id)),
                      ),
                      const LunaGlassCardDivider(),
                      LunaSettingsRow(
                        rowKey: RoleSettingsScreen.memoryRowKey,
                        icon: (color) =>
                            LunaGlyph.memory(size: 20, color: color),
                        title: '记忆',
                        onTap: () =>
                            _open(context, CharacterMemoryScreen(cardId: id)),
                      ),
                    ],
                  ),
                ),
                const SizedBox(height: 18),
                LiquidGlassCard(
                  key: RoleSettingsScreen.clearChatButtonKey,
                  borderRadius: 24,
                  rimIntensity: 0.56,
                  frostStrength: 0.38,
                  rimAngleRad: -0.52,
                  interactive: !_clearing,
                  onTap: _clearing ? null : _handleClearChat,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 18,
                    vertical: 15,
                  ),
                  child: SizedBox(
                    width: double.infinity,
                    child: Row(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [
                        LunaGlyph.trash(size: 17.5, color: dangerColor),
                        const SizedBox(width: 8),
                        Text(
                          _clearing ? '正在清空…' : '清空聊天记录',
                          style: TextStyle(
                            color: dangerColor,
                            fontSize: 15.0,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ],
            ];
          },
        );
      },
    );
  }
}

class PersonaCollectionScreen extends StatefulWidget {
  const PersonaCollectionScreen({super.key});

  static const addKey = Key('luna_role_collection_add');

  @override
  State<PersonaCollectionScreen> createState() =>
      _PersonaCollectionScreenState();
}

class _PersonaCollectionScreenState extends State<PersonaCollectionScreen> {
  final _scroll = ScrollController();
  bool _busy = false;

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  Future<void> _edit(Future<void> Function() action) async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      await action();
    } catch (_) {
      if (mounted) showLunaToast(context, '角色操作未完成', isError: true);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _create() => _edit(() async {
    final bool? created = await Navigator.of(context).push<bool>(
      LunaGlassPageRoute<bool>(
        builder: (_) => const PersonaScreen(isCreating: true),
      ),
    );
    if (created == true && mounted) {
      showLunaToast(context, '已添加角色');
    }
  });

  Future<void> _delete(CharacterCardDto card) async {
    final name = LunaRustBridge.displayNameFor(card.id);
    final confirmed = await showLunaDestructiveConfirmation(
      context,
      title: '删除「$name」？',
      message: '将永久删除该角色卡、聊天记录、模型配置与记忆。',
      confirmLabel: '删除',
    );
    if (!confirmed || !mounted) return;
    await _edit(() async {
      await LunaRoleChatActions.deleteRoleChat?.call(card.id);
      await LunaRustBridge.deleteCharacterCardEntry(card.id);
    });
  }

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder(
      valueListenable: LunaRustBridge.personaLibrary,
      builder: (context, library, _) => LunaSettingsPage.slivers(
        screenKey: const Key('luna_role_collection'),
        controller: _scroll,
        adaptiveGlass: true,
        header: LunaGlassPageHeader(
          title: '人设集',
          onBack: () => Navigator.maybePop(context),
          trailing: Builder(
            builder: (context) => LiquidGlassCircleButton(
              key: PersonaCollectionScreen.addKey,
              semanticsLabel: '新建角色卡',
              onTap: _create,
              child: LunaGlyph.plus(
                size: 19,
                color: LunaBackdropStyle.glassForegroundOf(context),
              ),
            ),
          ),
        ),
        slivers: [
          SliverList.separated(
            itemCount: library.cards.length,
            separatorBuilder: (_, _) => const SizedBox(height: 10),
            itemBuilder: (context, index) {
              final card = library.cards[index];
              final ink = LunaBackdropStyle.glassForegroundOf(context);
              final String displayName = LunaRustBridge.displayNameFor(card.id);
              return LiquidGlassCard(
                key: ValueKey(card.id),
                borderRadius: 24,
                child: LunaSettingsRow(
                  leading: LunaCharacterAvatar(
                    cardId: card.id,
                    displayName: displayName,
                    avatarPath: card.avatarPath,
                    size: 34,
                  ),
                  title: displayName,
                  trailingText: card.isDefault ? '默认' : null,
                  onTap: () =>
                      _open(context, RoleSettingsScreen(cardId: card.id)),
                  verticalPadding: 12,
                  actions: [
                    if (!card.isDefault)
                      IconButton(
                        tooltip: '删除角色卡',
                        padding: EdgeInsets.zero,
                        visualDensity: VisualDensity.compact,
                        onPressed: _busy ? null : () => _delete(card),
                        icon: LunaGlyph.trash(
                          size: 17,
                          color: ink.withValues(alpha: .72),
                        ),
                      ),
                  ],
                ),
              );
            },
          ),
        ],
      ),
    );
  }
}

class MemoryCollectionScreen extends StatefulWidget {
  const MemoryCollectionScreen({super.key});

  @override
  State<MemoryCollectionScreen> createState() => _MemoryCollectionScreenState();
}

class _MemoryCollectionScreenState extends State<MemoryCollectionScreen> {
  final _scroll = ScrollController();
  final _counts = <String, Future<int>>{};

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  Future<void> _openMemory(String id) async {
    await _open(context, CharacterMemoryScreen(cardId: id));
    if (mounted) setState(() => _counts.remove(id));
  }

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder(
      valueListenable: LunaRustBridge.personaLibrary,
      builder: (context, library, _) => LunaSettingsPage.slivers(
        screenKey: const Key('luna_memory_collection'),
        controller: _scroll,
        adaptiveGlass: true,
        header: LunaGlassPageHeader(
          title: '记忆集',
          onBack: () => Navigator.maybePop(context),
        ),
        slivers: [
          SliverList.separated(
            itemCount: library.cards.length,
            separatorBuilder: (_, _) => const SizedBox(height: 10),
            itemBuilder: (context, index) {
              final card = library.cards[index];
              final String displayName = LunaRustBridge.displayNameFor(card.id);
              return LiquidGlassCard(
                key: ValueKey(card.id),
                borderRadius: 24,
                child: FutureBuilder(
                  future: _counts.putIfAbsent(
                    card.id,
                    () => LunaRustBridge.countMemoryEntries(card.id),
                  ),
                  builder: (context, snapshot) => LunaSettingsRow(
                    leading: LunaCharacterAvatar(
                      cardId: card.id,
                      displayName: displayName,
                      avatarPath: card.avatarPath,
                      size: 34,
                    ),
                    title: displayName,
                    trailingText: snapshot.hasError
                        ? '读取失败'
                        : (snapshot.hasData ? '${snapshot.data} 条' : '读取中…'),
                    verticalPadding: 12,
                    onTap: () => _openMemory(card.id),
                  ),
                ),
              );
            },
          ),
        ],
      ),
    );
  }
}
