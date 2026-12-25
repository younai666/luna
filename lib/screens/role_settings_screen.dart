import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/chat/luna_role_chat_actions.dart';
import 'package:luna/screens/character_memory_screen.dart';
import 'package:luna/screens/customize_screen.dart';
import 'package:luna/screens/luna_character_card_transfer.dart';
import 'package:luna/screens/memory/dm_chat_search_screen.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/screens/role_chat_background_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart' show MemoryVaultCountDto;
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_liquid_droplet_button.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_surface.dart';

export 'package:luna/chat/luna_role_chat_actions.dart';

typedef LunaGroupRoleActions = ({
  Route<void> Function()? chatRoute,
  int Function() memberCount,
  Future<void> Function()? remove,
});

Future<void> _open(BuildContext context, Widget page) {
  HapticFeedback.selectionClick();
  return Navigator.of(context)
      .push<void>(LunaGlassPageRoute<void>(builder: (_) => page));
}

class RoleSettingsScreen extends StatefulWidget {
  const RoleSettingsScreen({
    super.key,
    required this.cardId,
    this.conversationId,
    this.onClearChat,
    this.groupActions,
  });

  final String cardId;
  final String? conversationId;
  final Future<void> Function()? onClearChat;
  final LunaGroupRoleActions? groupActions;

  static const screenKey = Key('luna_role_settings');
  static const modelRowKey = Key('luna_role_settings_model');
  static const personaRowKey = Key('luna_role_settings_persona');
  static const memoryRowKey = Key('luna_role_settings_memory');
  static const searchChatRowKey = Key('luna_role_settings_search_chat');
  static const chatBackgroundRowKey = Key('luna_role_settings_chat_bg');
  static const clearChatButtonKey = Key('luna_role_settings_clear_chat');

  @override
  State<RoleSettingsScreen> createState() => _RoleSettingsScreenState();
}

class _RoleSettingsScreenState extends State<RoleSettingsScreen> {
  final _scroll = ScrollController();
  bool _clearing = false;
  bool _removing = false;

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

  Future<void> _removeFromGroup() async {
    final actions = widget.groupActions;
    final remove = actions?.remove;
    if (actions == null || remove == null || _removing) return;
    if (actions.memberCount() <= 2) {
      showLunaToast(context, '至少保留 2 位成员');
      return;
    }
    setState(() => _removing = true);
    try {
      final name = LunaRustBridge.displayNameFor(widget.cardId);
      final confirmed = await showLunaDestructiveConfirmation(
        context,
        title: '将「$name」移出群聊？',
        confirmLabel: '移出',
      );
      if (!confirmed || !mounted) return;
      if (actions.memberCount() <= 2) {
        showLunaToast(context, '至少保留 2 位成员');
        return;
      }
      await remove();
      if (mounted && ModalRoute.isCurrentOf(context) == true) {
        Navigator.of(context).pop();
      }
    } catch (_) {
      if (mounted) showLunaToast(context, '无法移出群聊', isError: true);
    } finally {
      if (mounted) setState(() => _removing = false);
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
            final groupActions = widget.groupActions;
            final bool isStandard =
                LunaThemeScope.surfaceStyleOf(context) ==
                LunaSurfaceStyle.standard;
            final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
            final bool isLight =
                LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light;
            final Color dangerColor = isStandard
                ? scheme.error
                : (isLight
                      ? const Color(0xFFB33857)
                      : const Color(0xFFE98896));
            final String originalName = card?.name.trim() ?? '';
            final String remarkName = card?.remarkName.trim() ?? '';
            final bool showOriginalName =
                remarkName.isNotEmpty &&
                originalName.isNotEmpty &&
                remarkName != originalName;
            final String description = card?.description.trim() ?? '';
            final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
            final Color mutedInk = isStandard
                ? scheme.onSurfaceVariant
                : foreground.withValues(alpha: 0.70);
            final bool hasSearchChat =
                widget.conversationId != null &&
                widget.conversationId!.isNotEmpty;
            return [
              if (card != null) ...[
                // Top compact character identity card
                LunaSurface(
                  borderRadius: prism.AppCorner.xl,
                  rimIntensity: 0.60,
                  frostStrength: 0.38,
                  rimAngleRad: -0.24,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 18,
                    vertical: 15,
                  ),
                  child: Row(
                    children: [
                      LunaCharacterAvatar(
                        cardId: id,
                        displayName: card.displayName,
                        avatarPath: card.avatarPath,
                        size: 48,
                      ),
                      const SizedBox(width: 14),
                      Expanded(
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Row(
                              children: [
                                Flexible(
                                  child: Text(
                                    card.displayName,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      color: foreground,
                                      fontSize: 16.5,
                                      fontWeight: FontWeight.w600,
                                    ),
                                  ),
                                ),
                                if (showOriginalName) ...[
                                  const SizedBox(width: 8),
                                  Flexible(
                                    child: Text(
                                      originalName,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        color: mutedInk,
                                        fontSize: 13.0,
                                        fontWeight: FontWeight.w400,
                                      ),
                                    ),
                                  ),
                                ],
                              ],
                            ),
                            if (description.isNotEmpty) ...[
                              const SizedBox(height: 3),
                              Text(
                                description,
                                maxLines: 2,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  color: mutedInk,
                                  fontSize: 13.0,
                                  height: 1.38,
                                ),
                              ),
                            ],
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(height: 14),
                // Card 1: About the character (Persona + Memory)
                LunaSurface(
                  borderRadius: prism.AppCorner.xl,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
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
                const SizedBox(height: 14),
                // Card 2: Chat (Search history + Chat background)
                LunaSurface(
                  borderRadius: prism.AppCorner.xl,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (hasSearchChat) ...[
                        LunaSettingsRow(
                          rowKey: RoleSettingsScreen.searchChatRowKey,
                          icon: (color) =>
                              LunaGlyph.search(size: 20, color: color),
                          title: '查找聊天记录',
                          onTap: () => _open(
                            context,
                            DmChatSearchScreen(
                              conversationId: widget.conversationId!,
                              cardId: id,
                              cardName: card.displayName,
                            ),
                          ),
                        ),
                        const LunaGlassCardDivider(),
                      ],
                      ValueListenableBuilder<
                        Map<String, RoleChatBackgroundDto>
                      >(
                        valueListenable: LunaRustBridge.roleChatBackgrounds,
                        builder: (_, backgrounds, _) {
                          final bg = backgrounds[id];
                          final status = bg == null
                              ? '默认'
                              : (bg.chatBgImagePath.isNotEmpty
                                    ? '自定义图片'
                                    : (bg.chatBgColor != 0 ? '自定义纯色' : '默认'));
                          return LunaSettingsRow(
                            rowKey: RoleSettingsScreen.chatBackgroundRowKey,
                            icon: (color) =>
                                LunaGlyph.photo(size: 20, color: color),
                            title: '聊天背景',
                            trailingText: status,
                            onTap: () => _open(
                              context,
                              RoleChatBackgroundScreen(cardId: id),
                            ),
                          );
                        },
                      ),
                    ],
                  ),
                ),
                const SizedBox(height: 14),
                // Card 3: Engine / Model (single-line right-aligned ellipsis)
                LunaSurface(
                  borderRadius: prism.AppCorner.xl,
                  child: ValueListenableBuilder<ProviderConfigDto>(
                    valueListenable: LunaRustBridge.textModelFor(id),
                    builder: (_, textCfg, _) => LunaSettingsRow(
                      rowKey: RoleSettingsScreen.modelRowKey,
                      icon: (color) =>
                          LunaGlyph.customize(size: 20, color: color),
                      title: '模型',
                      wrapValue: false,
                      trailingText: textCfg.primaryModel.isEmpty
                          ? null
                          : textCfg.primaryModel,
                      onTap: () => _open(context, CustomizeScreen(cardId: id)),
                    ),
                  ),
                ),
                const SizedBox(height: 22),
                LunaSurface(
                  key: RoleSettingsScreen.clearChatButtonKey,
                  borderRadius: prism.AppCorner.xl,
                  rimIntensity: 0.56,
                  frostStrength: 0.38,
                  rimAngleRad: -0.52,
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
                if (groupActions != null &&
                    (groupActions.chatRoute != null ||
                        groupActions.remove != null)) ...[
                  const SizedBox(height: 16),
                  LunaSurface(
                    borderRadius: prism.AppCorner.xl,
                    child: Column(
                      children: [
                        if (groupActions.chatRoute case final open?)
                          LunaSettingsRow(
                            icon: (ink) => LunaGlyph.bubble(color: ink),
                            title: '发消息',
                            onTap: _removing
                                ? null
                                : () {
                                    HapticFeedback.selectionClick();
                                    Navigator.of(context)
                                        .pushReplacement<void, void>(open());
                                  },
                          ),
                        if (groupActions.chatRoute != null &&
                            groupActions.remove != null)
                          const LunaGlassCardDivider(),
                        if (groupActions.remove != null)
                          LunaSettingsRow(
                            icon: (ink) => LunaGlyph.minus(color: ink),
                            title: '移出群聊',
                            titleColor: isStandard
                                ? scheme.error
                                : LunaColors.warningOnGlass(context),
                            showChevron: false,
                            onTap: _removing ? null : _removeFromGroup,
                          ),
                      ],
                    ),
                  ),
                ],
              ],
            ];
          },
        );
      },
    );
  }
}

enum _PersonaCollectionAddAction { create, importCard }

class PersonaCollectionScreen extends StatefulWidget {
  const PersonaCollectionScreen({super.key});

  static const addKey = Key('luna_role_collection_add');
  static const createItemKey = Key('luna_role_collection_create_item');
  static const importItemKey = Key('luna_role_collection_import_item');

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

  Future<void> _importCard() =>
      _edit(() => LunaCharacterCardTransfer.import(context));

  Future<void> _delete(BuildContext anchor, CharacterCardDto card) async {
    final name = card.displayName;
    final confirmed = await showLunaDestructiveConfirmation(
      anchor,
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
  Widget build(BuildContext context) => _cardCollectionPage(
    context,
    screenKey: const Key('luna_role_collection'),
    controller: _scroll,
    title: '我的角色',
    trailing: LunaLiquidDropletButton<_PersonaCollectionAddAction>(
      buttonKey: PersonaCollectionScreen.addKey,
      size: 46,
      menuWidth: 168,
      rotateIconOnOpen: true,
      enabled: !_busy,
      semanticsLabel: '添加或导入角色',
      iconBuilder: (_, color) => LunaGlyph.plus(size: 19, color: color),
      actionsBuilder: (_) => <LunaFluidMenuAction<_PersonaCollectionAddAction>>[
        LunaFluidMenuAction<_PersonaCollectionAddAction>(
          itemKey: PersonaCollectionScreen.createItemKey,
          value: _PersonaCollectionAddAction.create,
          label: '新建角色',
          icon: (color) => LunaGlyph.plus(size: 18, color: color),
        ),
        LunaFluidMenuAction<_PersonaCollectionAddAction>(
          itemKey: PersonaCollectionScreen.importItemKey,
          value: _PersonaCollectionAddAction.importCard,
          label: '导入角色卡',
          icon: (color) => LunaGlyph.download(size: 18, color: color),
        ),
      ],
      onSelected: (action) {
        if (action == _PersonaCollectionAddAction.create) {
          _create();
        } else {
          _importCard();
        }
      },
    ),
    itemBuilder: (context, card) {
      final bool isStandard = LunaSurface.isStandardOf(context);
      final Color actionInk = isStandard
          ? prism.Theme.of(context).colorScheme.onSurfaceVariant
          : LunaBackdropStyle.glassForegroundOf(context).withValues(alpha: .72);
      return LunaSettingsRow(
        leading: LunaCharacterAvatar(
          cardId: card.id,
          displayName: card.displayName,
          avatarPath: card.avatarPath,
          size: 34,
        ),
        title: card.displayName,
        trailingText: card.isDefault ? '默认' : null,
        onTap: () => _open(context, RoleSettingsScreen(cardId: card.id)),
        verticalPadding: 12,
        actions: [
          if (!card.isDefault)
            Tooltip(
              message: '删除角色卡',
              child: Semantics(
                button: true,
                label: '删除角色卡',
                child: prism.PressSurface(
                  fill: const Color(0x00000000),
                  shape: const CircleBorder(),
                  inkColor: actionInk,
                  inert: _busy,
                  showsHover: !_busy,
                  onPressed: _busy
                      ? null
                      : () {
                          HapticFeedback.selectionClick();
                          _delete(context, card);
                        },
                  child: Center(
                    child: LunaGlyph.trash(size: 17, color: actionInk),
                  ),
                ),
              ),
            ),
        ],
      );
    },
  );
}

class MemoryCollectionScreen extends StatefulWidget {
  const MemoryCollectionScreen({super.key});

  @override
  State<MemoryCollectionScreen> createState() => _MemoryCollectionScreenState();
}

class _MemoryCollectionScreenState extends State<MemoryCollectionScreen> {
  final _scroll = ScrollController();
  final _counts = <String, Future<MemoryVaultCountDto>>{};

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  Future<void> _openMemory(String id) async {
    await _open(context, CharacterMemoryScreen(cardId: id));
    if (mounted) {
      setState(() {
        _counts.remove(id);
      });
    }
  }

  String _formatCount(AsyncSnapshot<MemoryVaultCountDto> snapshot) {
    if (snapshot.hasError) return '读取失败';
    final data = snapshot.data;
    if (data == null) return '读取中…';
    if (data.pendingReviewCount > 0) {
      return '${data.visibleCount} 条 · ${data.pendingReviewCount} 待确认';
    }
    return '${data.visibleCount} 条';
  }

  @override
  Widget build(BuildContext context) => _cardCollectionPage(
    context,
    screenKey: const Key('luna_memory_collection'),
    controller: _scroll,
    title: '记忆集',
    itemBuilder: (context, card) => FutureBuilder<MemoryVaultCountDto>(
      future: _counts.putIfAbsent(
        card.id,
        () => LunaRustBridge.countMemorySummary(card.id),
      ),
      builder: (context, snapshot) => LunaSettingsRow(
        leading: LunaCharacterAvatar(
          cardId: card.id,
          displayName: card.displayName,
          avatarPath: card.avatarPath,
          size: 34,
        ),
        title: card.displayName,
        trailingText: _formatCount(snapshot),
        verticalPadding: 12,
        onTap: () => _openMemory(card.id),
      ),
    ),
  );
}

class ModelCollectionScreen extends StatefulWidget {
  const ModelCollectionScreen({super.key});

  static const screenKey = Key('luna_model_collection');

  @override
  State<ModelCollectionScreen> createState() => _ModelCollectionScreenState();
}

class _ModelCollectionScreenState extends State<ModelCollectionScreen> {
  final _scroll = ScrollController();

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final bool isStandard = LunaSurface.isStandardOf(context);
    final Color noteColor = isStandard
        ? prism.Theme.of(context).colorScheme.onSurfaceVariant
        : LunaBackdropStyle.pageForegroundOf(context).withValues(alpha: 0.65);
    return _cardCollectionPage(
      context,
      screenKey: ModelCollectionScreen.screenKey,
      controller: _scroll,
      title: '模型与 API',
      headerSliver: SliverToBoxAdapter(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(6, 0, 6, 12),
          child: Text(
            '模型配置按角色独立保存，点击角色即可配置文本、生图或语音模型。',
            style: TextStyle(color: noteColor, fontSize: 12.8, height: 1.45),
          ),
        ),
      ),
      itemBuilder: (context, card) => ValueListenableBuilder<ProviderConfigDto>(
        valueListenable: LunaRustBridge.textModelFor(card.id),
        builder: (context, textCfg, _) => LunaSettingsRow(
          leading: LunaCharacterAvatar(
            cardId: card.id,
            displayName: card.displayName,
            avatarPath: card.avatarPath,
            size: 34,
          ),
          title: card.displayName,
          trailingText: textCfg.primaryModel.isEmpty
              ? '未配置'
              : textCfg.primaryModel,
          wrapValue: textCfg.primaryModel.isNotEmpty,
          highlightValue: textCfg.primaryModel.isNotEmpty,
          verticalPadding: 12,
          onTap: () => _open(context, CustomizeScreen(cardId: card.id)),
        ),
      ),
    );
  }
}

Widget _cardCollectionPage(
  BuildContext context, {
  required Key screenKey,
  required ScrollController controller,
  required String title,
  Widget? trailing,
  Widget? headerSliver,
  required Widget Function(BuildContext, CharacterCardDto) itemBuilder,
}) => ValueListenableBuilder(
  valueListenable: LunaRustBridge.personaLibrary,
  builder: (context, library, _) => LunaSettingsPage.slivers(
    screenKey: screenKey,
    controller: controller,
    adaptiveGlass: true,
    header: LunaGlassPageHeader(
      title: title,
      onBack: () => Navigator.maybePop(context),
      trailing: trailing,
    ),
    slivers: [
      ?headerSliver,
      SliverList.separated(
        itemCount: library.cards.length,
        separatorBuilder: (_, _) => const SizedBox(height: 10),
        itemBuilder: (context, index) {
          final card = library.cards[index];
          return LunaSurface(
            key: ValueKey(card.id),
            borderRadius: prism.AppCorner.xl,
            child: itemBuilder(context, card),
          );
        },
      ),
    ],
  ),
);
