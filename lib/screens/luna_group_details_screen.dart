import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/screens/luna_group_editor_screen.dart';
import 'package:luna/screens/luna_group_search_screen.dart';
import 'package:luna/screens/memory/group_memory_screen.dart';
import 'package:luna/services/luna_group_chats.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_glass_switch.dart';
import 'package:luna/widgets/luna_glass_text_editor.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_surface.dart';

/// Returns true when the group has been deleted.
class LunaGroupDetailsScreen extends StatefulWidget {
  const LunaGroupDetailsScreen({
    super.key,
    required this.details,
    required this.groups,
    this.onOpenRole,
    this.onSearchResult,
  });

  final GroupDetailsDto details;
  final LunaGroupChats groups;
  final ValueChanged<String>? onOpenRole;
  final ValueChanged<String>? onSearchResult;

  static const screenKey = Key('luna_group_details');
  static const addKey = Key('luna_group_details_add');
  static const removeKey = Key('luna_group_details_remove');
  static const nameKey = Key('luna_group_details_name');
  static const announcementKey = Key('luna_group_details_announcement');
  static const nicknameKey = Key('luna_group_details_nickname');
  static const searchKey = Key('luna_group_details_search');
  static const groupMemoryKey = Key('luna_group_details_memory');
  static const pinKey = Key('luna_group_details_pin');
  static const clearKey = Key('luna_group_details_clear');
  static const deleteKey = Key('luna_group_details_delete');
  static const editFieldKey = Key('luna_group_details_edit_field');
  static const dialogConfirmKey = Key('luna_group_details_dialog_confirm');

  @override
  State<LunaGroupDetailsScreen> createState() => _LunaGroupDetailsScreenState();
}

class _LunaGroupDetailsScreenState extends State<LunaGroupDetailsScreen> {
  final _scroll = ScrollController();
  String get _id => widget.details.group.groupId;
  GroupDetailsDto get _details =>
      widget.groups.detailsFor(_id) ?? widget.details;
  bool _working = false;

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  Future<void> _work(Future<void> Function() run, String failure) async {
    if (_working) return;
    setState(() => _working = true);
    try {
      await run();
    } catch (_) {
      if (mounted) showLunaToast(context, failure, isError: true);
    } finally {
      if (mounted) setState(() => _working = false);
    }
  }

  Future<void> _pickMembers({required bool add}) => _work(() async {
    await Navigator.of(context).push<GroupDetailsDto>(
      LunaGlassPageRoute<GroupDetailsDto>(
        builder: (_) => add
            ? LunaGroupEditorScreen.add(group: _details, groups: widget.groups)
            : LunaGroupEditorScreen.remove(
                group: _details,
                groups: widget.groups,
              ),
      ),
    );
  }, '无法更新群成员');

  Future<void> _editMetadata(BuildContext glassContext, {required bool name}) =>
      _work(() async {
        final group = _details.group;
        final previous = name ? group.name : group.announcement;
        final edited = await showLunaGlassTextEditor(
          glassContext,
          title: name ? '群名' : '群公告',
          initialText: previous,
          limit: name ? 64 : 2000,
          maxLines: name ? 1 : 5,
          allowEmpty: !name,
          fieldKey: LunaGroupDetailsScreen.editFieldKey,
          confirmKey: LunaGroupDetailsScreen.dialogConfirmKey,
        );
        if (edited == null || edited == previous || !mounted) return;
        await widget.groups.editGroup(
          _id,
          name: name ? edited : _details.group.name,
          announcement: name ? _details.group.announcement : edited,
        );
      }, '无法保存群聊信息');

  Future<void> _editNickname(BuildContext context) => _work(() async {
    final previous = _details.group.userGroupNickname;
    final next = await showLunaGlassTextEditor(
      context,
      title: '我在本群的昵称',
      initialText: previous,
      limit: 32,
      fieldKey: LunaGroupDetailsScreen.editFieldKey,
      confirmKey: LunaGroupDetailsScreen.dialogConfirmKey,
    );
    if (next != null && next != previous && mounted) {
      await widget.groups.setUserNickname(_id, next);
    }
  }, '昵称未保存');

  Future<void> _openSearch() async {
    final route = LunaGlassPageRoute<String>(
      builder: (_) => LunaGroupSearchScreen(details: _details),
    );
    final id = await Navigator.of(context).push(route);
    await route.completed;
    if (id == null || !mounted) return;
    widget.onSearchResult?.call(id);
    Navigator.of(context).pop(false);
  }

  Future<void> _destructive(
    BuildContext glassContext, {
    required bool delete,
  }) => _work(() async {
    final confirmed = await showLunaGlassPopup<bool>(
      glassContext,
      builder: (context) => LunaGlassDialog(
        title: delete ? '删除并退出群聊？' : '清空群记录？',
        confirmLabel: delete ? '删除' : '清空',
        confirmKey: LunaGroupDetailsScreen.dialogConfirmKey,
        onConfirm: () => Navigator.pop(context, true),
      ),
    );
    if (confirmed != true || !mounted) return;
    await (delete ? widget.groups.delete(_id) : widget.groups.clear(_id));
    if (!mounted) return;
    if (delete) {
      Navigator.of(context).pop(true);
    } else {
      showLunaToast(context, '已清空群记录');
    }
  }, delete ? '无法删除群聊' : '无法清空群记录');

  @override
  Widget build(BuildContext context) => PopScope<bool>(
    canPop: !_working,
    child: ListenableBuilder(
      listenable: widget.groups,
      builder: (_, _) => LunaSettingsPage(
        screenKey: LunaGroupDetailsScreen.screenKey,
        controller: _scroll,
        adaptiveGlass: true,
        header: LunaGlassPageHeader(
          title: '群聊详情',
          onBack: () => Navigator.of(context).maybePop(),
        ),
        buildChildren: (context) => [
          ValueListenableBuilder(
            valueListenable: LunaRustBridge.personaLibrary,
            builder: (context, library, _) {
              final members = _details.members;
              final memberIds = members.map((member) => member.cardId).toSet();
              final canAdd =
                  members.length < LunaGroupEditorScreen.maximumMembers &&
                  library.cards.any((card) => !memberIds.contains(card.id));
              final canRemove =
                  members.length > LunaGroupEditorScreen.minimumMembers;
              return _MemberGrid(
                members: members,
                avatarPaths: {
                  for (final card in library.cards) card.id: card.avatarPath,
                },
                showAdd: canAdd,
                showRemove: canRemove,
                onOpen: _working ? null : widget.onOpenRole,
                onAdd: !_working && canAdd
                    ? () => _pickMembers(add: true)
                    : null,
                onRemove: !_working && canRemove
                    ? () => _pickMembers(add: false)
                    : null,
              );
            },
          ),
          const SizedBox(height: 14),
          LunaSurface(
            borderRadius: prism.AppCorner.xl,
            child: Column(
              children: [
                LunaSettingsRow(
                  rowKey: LunaGroupDetailsScreen.nameKey,
                  icon: (ink) => LunaGlyph.newChat(color: ink),
                  title: '群名',
                  trailingText: _details.group.name,
                  onTap: _working
                      ? null
                      : () => _editMetadata(context, name: true),
                ),
                const LunaGlassCardDivider(),
                LunaSettingsRow(
                  rowKey: LunaGroupDetailsScreen.announcementKey,
                  icon: (ink) => LunaGlyph.receipt(color: ink),
                  title: '群公告',
                  trailingText: _details.group.announcement,
                  onTap: _working
                      ? null
                      : () => _editMetadata(context, name: false),
                ),
                const LunaGlassCardDivider(),
                LunaSettingsRow(
                  rowKey: LunaGroupDetailsScreen.nicknameKey,
                  icon: (ink) => LunaGlyph.rename(color: ink),
                  title: '我在本群的昵称',
                  trailingText: _details.effectiveUserName,
                  onTap: _working ? null : () => _editNickname(context),
                ),
                const LunaGlassCardDivider(),
                LunaSettingsRow(
                  rowKey: LunaGroupDetailsScreen.searchKey,
                  icon: (ink) => LunaGlyph.search(color: ink),
                  title: '查找聊天记录',
                  onTap: _working ? null : _openSearch,
                ),
                const LunaGlassCardDivider(),
                LunaSettingsRow(
                  rowKey: LunaGroupDetailsScreen.groupMemoryKey,
                  icon: (ink) => LunaGlyph.memory(color: ink),
                  title: '群聊记忆',
                  onTap: _working
                      ? null
                      : () {
                          HapticFeedback.selectionClick();
                          Navigator.of(context).push<void>(
                            LunaGlassPageRoute<void>(
                              builder: (_) => GroupMemoryScreen(
                                groupId: _id,
                                groupName: _details.group.name,
                              ),
                            ),
                          );
                        },
                ),
                const LunaGlassCardDivider(),
                LunaSettingsRow(
                  rowKey: LunaGroupDetailsScreen.pinKey,
                  icon: (ink) => LunaGlyph.pin(color: ink),
                  title: '置顶聊天',
                  showChevron: false,
                  verticalPadding: 11,
                  onTap: _working ? null : () => widget.groups.togglePin(_id),
                  trailing: LunaGlassSwitch(
                    value: widget.groups.isPinned(_id),
                    enabled: !_working,
                    semanticsLabel: '置顶聊天',
                    onChanged: (value) => widget.groups.setPinned(_id, value),
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 14),
          LunaSurface(
            borderRadius: prism.AppCorner.xl,
            child: Column(
              children: [
                LunaSettingsRow(
                  rowKey: LunaGroupDetailsScreen.clearKey,
                  icon: (ink) => LunaGlyph.trash(color: ink),
                  title: '清空群记录',
                  showChevron: false,
                  onTap: _working
                      ? null
                      : () => _destructive(context, delete: false),
                ),
                const LunaGlassCardDivider(),
                LunaSettingsRow(
                  rowKey: LunaGroupDetailsScreen.deleteKey,
                  icon: (ink) => LunaGlyph.close(color: ink),
                  title: '删除并退出',
                  titleColor:
                      LunaThemeScope.surfaceStyleOf(context) ==
                          LunaSurfaceStyle.standard
                      ? prism.Theme.of(context).colorScheme.error
                      : LunaColors.warningOnGlass(context),
                  showChevron: false,
                  onTap: _working
                      ? null
                      : () => _destructive(context, delete: true),
                ),
              ],
            ),
          ),
        ],
      ),
    ),
  );
}

class _MemberGrid extends StatelessWidget {
  const _MemberGrid({
    required this.members,
    required this.avatarPaths,
    required this.showAdd,
    required this.showRemove,
    required this.onOpen,
    required this.onAdd,
    required this.onRemove,
  });

  final List<GroupMemberDto> members;
  final Map<String, String> avatarPaths;
  final bool showAdd;
  final bool showRemove;
  final ValueChanged<String>? onOpen;
  final VoidCallback? onAdd;
  final VoidCallback? onRemove;

  @override
  Widget build(BuildContext context) {
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    const gap = 8.0;
    return LunaSurface(
      borderRadius: prism.AppCorner.xl,
      padding: const EdgeInsets.fromLTRB(14, 16, 14, 14),
      child: LayoutBuilder(
        builder: (context, limits) {
          final columns = (limits.maxWidth / 63).floor().clamp(2, 5);
          final width = (limits.maxWidth - (columns - 1) * gap) / columns;
          final size = math.min(48.0, width);
          return Wrap(
            spacing: gap,
            runSpacing: 14,
            children: [
              for (final member in members)
                SizedBox(
                  width: width,
                  child: prism.PressSurface(
                    key: ValueKey('luna_group_member_${member.cardId}'),
                    fill: const Color(0x00000000),
                    shape: prism.AppShape.all(prism.AppCorner.md),
                    inkColor: ink,
                    inert: onOpen == null,
                    showsHover: onOpen != null,
                    padding: const EdgeInsets.symmetric(vertical: 2),
                    onPressed: onOpen == null
                        ? null
                        : () {
                            HapticFeedback.selectionClick();
                            onOpen!(member.cardId);
                          },
                    child: Column(
                      spacing: 5,
                      children: [
                        ExcludeSemantics(
                          child: LunaCharacterAvatar(
                            cardId: member.cardId,
                            displayName: member.nickname,
                            avatarPath: avatarPaths[member.cardId] ?? '',
                            size: size,
                            cornerRadius: size * .24,
                            adaptiveMonogram: true,
                          ),
                        ),
                        Text(
                          member.nickname,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          textAlign: TextAlign.center,
                          style: TextStyle(color: ink, fontSize: 12.5),
                        ),
                      ],
                    ),
                  ),
                ),
              if (showAdd)
                SizedBox(
                  width: width,
                  child: _MemberControl(
                    controlKey: LunaGroupDetailsScreen.addKey,
                    size: size,
                    label: '添加成员',
                    onTap: onAdd,
                    icon: LunaGlyph.plus(size: 19, color: ink),
                  ),
                ),
              if (showRemove)
                SizedBox(
                  width: width,
                  child: _MemberControl(
                    controlKey: LunaGroupDetailsScreen.removeKey,
                    size: size,
                    label: '移除成员',
                    onTap: onRemove,
                    icon: LunaGlyph.minus(size: 19, color: ink),
                  ),
                ),
            ],
          );
        },
      ),
    );
  }
}

class _MemberControl extends StatelessWidget {
  const _MemberControl({
    required this.controlKey,
    required this.size,
    required this.label,
    required this.onTap,
    required this.icon,
  });

  final Key controlKey;
  final double size;
  final String label;
  final VoidCallback? onTap;
  final Widget icon;

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final canTap = onTap != null;
    final Color fill = isStandard
        ? (scheme.brightness == Brightness.dark
              ? scheme.surfaceContainerHighest
              : scheme.surfaceContainerHigh)
        : const Color(0x00000000);
    final BorderSide side = isStandard
        ? BorderSide(
            color: scheme.outlineVariant.withValues(alpha: 0.42),
            width: 0.8,
          )
        : BorderSide(color: ink.withValues(alpha: .26));
    return Center(
      child: Semantics(
        key: controlKey,
        label: label,
        button: true,
        enabled: canTap,
        onTap: onTap,
        excludeSemantics: true,
        child: AnimatedOpacity(
          opacity: canTap ? 1 : .42,
          duration: LunaGlassMotion.shortDuration(context),
          curve: LunaGlassMotion.ease,
          child: SizedBox.square(
            dimension: size,
            child: prism.PressSurface(
              fill: fill,
              shape: prism.AppShape.all(size * .24),
              side: side,
              inkColor: ink,
              inert: !canTap,
              showsHover: canTap,
              onPressed: onTap == null
                  ? null
                  : () {
                      HapticFeedback.selectionClick();
                      onTap!();
                    },
              child: Center(child: icon),
            ),
          ),
        ),
      ),
    );
  }
}
