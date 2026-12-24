import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_group_chats.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

enum _GroupEdit { create, add, remove }

typedef _RoleOption = ({
  String cardId,
  String name,
  String avatarPath,
  String roleSummary,
});

class LunaGroupEditorScreen extends StatefulWidget {
  const LunaGroupEditorScreen.create({super.key})
    : _edit = _GroupEdit.create,
      group = null,
      groups = null;

  const LunaGroupEditorScreen.add({
    super.key,
    required GroupDetailsDto this.group,
    required LunaGroupChats this.groups,
  }) : _edit = _GroupEdit.add;

  const LunaGroupEditorScreen.remove({
    super.key,
    required GroupDetailsDto this.group,
    required LunaGroupChats this.groups,
  }) : _edit = _GroupEdit.remove;

  final _GroupEdit _edit;
  final GroupDetailsDto? group;
  final LunaGroupChats? groups;

  static const minimumMembers = 2;
  static const maximumMembers = 10;
  static const screenKey = Key('luna_group_editor');
  static const confirmKey = Key('luna_group_editor_confirm');
  static const nameKey = Key('luna_group_editor_name');
  static const announcementKey = Key('luna_group_editor_announcement');
  static Key roleKey(String cardId) => ValueKey('luna_group_editor_$cardId');

  @override
  State<LunaGroupEditorScreen> createState() => _LunaGroupEditorScreenState();
}

class _LunaGroupEditorScreenState extends State<LunaGroupEditorScreen> {
  final _name = TextEditingController();
  final _announcement = TextEditingController();
  final _scroll = ScrollController();
  final _selection = <String>{};
  GroupDetailsDto? get _group => widget.group;
  bool _saving = false;

  String get _title => switch (widget._edit) {
    _GroupEdit.create => '发起群聊',
    _GroupEdit.add => '添加成员',
    _GroupEdit.remove => '移除成员',
  };

  int get _minimumSelection => widget._edit == _GroupEdit.create
      ? LunaGroupEditorScreen.minimumMembers
      : 1;

  int get _limit => switch (widget._edit) {
    _GroupEdit.create => LunaGroupEditorScreen.maximumMembers,
    _GroupEdit.add =>
      LunaGroupEditorScreen.maximumMembers - _group!.members.length,
    _GroupEdit.remove =>
      (_group!.members.length - LunaGroupEditorScreen.minimumMembers).clamp(
        0,
        LunaGroupEditorScreen.maximumMembers,
      ),
  };

  @override
  void dispose() {
    _name.dispose();
    _announcement.dispose();
    _scroll.dispose();
    super.dispose();
  }

  List<_RoleOption> _options(List<CharacterCardDto> cards) {
    final memberIds = _group?.members.map((member) => member.cardId).toSet();
    if (widget._edit == _GroupEdit.remove) {
      final byId = {for (final card in cards) card.id: card};
      return [
        for (final member in _group!.members)
          (
            cardId: member.cardId,
            name: member.nickname,
            avatarPath: byId[member.cardId]?.avatarPath ?? '',
            roleSummary: member.roleSummary,
          ),
      ];
    }
    return [
      for (final card in cards)
        if (memberIds?.contains(card.id) != true)
          (
            cardId: card.id,
            name: card.displayName,
            avatarPath: card.avatarPath,
            roleSummary: card.description,
          ),
    ];
  }

  void _toggle(_RoleOption role, bool Function(String cardId) isAvailable) {
    if (_saving) return;
    if (!_selection.contains(role.cardId) &&
        _selection.where(isAvailable).length >= _limit) {
      showLunaToast(
        context,
        widget._edit == _GroupEdit.remove ? '至少保留 2 位成员' : '群聊最多 10 人',
      );
      return;
    }
    HapticFeedback.selectionClick();
    setState(() {
      if (!_selection.add(role.cardId)) _selection.remove(role.cardId);
    });
  }

  GroupMemberInput _memberInput(_RoleOption role) => GroupMemberInput(
    cardId: role.cardId,
    nickname: role.name,
    roleSummary: role.roleSummary,
  );

  Future<void> _confirm(List<_RoleOption> selected) async {
    if (_saving ||
        selected.length < _minimumSelection ||
        selected.length > _limit) {
      return;
    }
    FocusManager.instance.primaryFocus?.unfocus();
    setState(() => _saving = true);
    try {
      final GroupDetailsDto updated;
      if (widget._edit == _GroupEdit.create) {
        final name = _name.text.trim();
        updated = await LunaGroupBridge.create(
          name: name.isEmpty
              ? selected.take(3).map((role) => role.name).join('、')
              : name,
          announcement: _announcement.text.trim(),
          members: selected.map(_memberInput).toList(growable: false),
        );
      } else {
        updated = await _changeMembers(selected);
      }
      if (!mounted) return;
      Navigator.of(context).pop(updated);
    } catch (_) {
      if (!mounted) return;
      showLunaToast(
        context,
        widget._edit == _GroupEdit.create ? '无法创建群聊' : '无法更新群成员',
        isError: true,
      );
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  Future<GroupDetailsDto> _changeMembers(List<_RoleOption> selected) async {
    final id = _group!.group.groupId;
    final groups = widget.groups!;
    return widget._edit == _GroupEdit.add
        ? groups.inviteMembers(id, selected.map(_memberInput).toList())
        : groups.removeMembers(id, [for (final role in selected) role.cardId]);
  }

  @override
  Widget build(
    BuildContext context,
  ) => ValueListenableBuilder<PersonaLibraryDto>(
    valueListenable: LunaRustBridge.personaLibrary,
    builder: (context, library, _) {
      final options = _options(library.cards);
      final byId = {for (final role in options) role.cardId: role};
      final selected = [for (final id in _selection) ?byId[id]];
      final canConfirm =
          !_saving &&
          selected.length >= _minimumSelection &&
          selected.length <= _limit;
      return PopScope<GroupDetailsDto>(
        canPop: !_saving,
        child: LunaSettingsPage.slivers(
          screenKey: LunaGroupEditorScreen.screenKey,
          controller: _scroll,
          adaptiveGlass: true,
          header: LunaGlassPageHeader(
            title: _title,
            onBack: () => Navigator.of(context).maybePop(),
            trailing: _GroupConfirmButton(
              enabled: canConfirm,
              label: widget._edit == _GroupEdit.create ? '创建群聊' : '确认$_title',
              onTap: () => _confirm([for (final id in _selection) ?byId[id]]),
            ),
          ),
          buildSlivers: (context) => [
            if (widget._edit == _GroupEdit.create)
              SliverToBoxAdapter(
                child: Padding(
                  padding: const EdgeInsets.only(bottom: 14),
                  child: _identityFields(context),
                ),
              ),
            if (widget._edit == _GroupEdit.create &&
                options.length < _minimumSelection)
              SliverToBoxAdapter(
                child: Padding(
                  padding: const EdgeInsets.only(bottom: 14),
                  child: LunaSurface(
                    borderRadius: prism.AppCorner.xl,
                    child: LunaSettingsRow(
                      title: '添加角色',
                      icon: (color) => LunaGlyph.plus(color: color),
                      onTap: () => Navigator.of(context).push<bool>(
                        LunaGlassPageRoute<bool>(
                          builder: (_) => const PersonaScreen(isCreating: true),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            if (widget._edit == _GroupEdit.create &&
                selected.length < _minimumSelection)
              SliverToBoxAdapter(
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(6, 0, 6, 8),
                  child: Text(
                    '至少选择 2 位角色才能发起群聊',
                    style: TextStyle(
                      color: LunaThemeScope.surfaceStyleOf(context) ==
                              LunaSurfaceStyle.standard
                          ? prism.Theme.of(context).colorScheme.onSurfaceVariant
                          : LunaBackdropStyle.glassForegroundOf(
                              context,
                            ).withValues(alpha: 0.65),
                      fontSize: 12.5,
                    ),
                  ),
                ),
              ),
            SliverList.builder(
              itemCount: options.length,
              itemBuilder: (context, index) {
                final role = options[index];
                final isSelected = _selection.contains(role.cardId);
                return _RoleRow(
                  key: ValueKey(role.cardId),
                  role: role,
                  selected: isSelected,
                  atLimit: !isSelected && selected.length >= _limit,
                  onTap: _saving ? null : () => _toggle(role, byId.containsKey),
                );
              },
            ),
          ],
        ),
      );
    },
  );

  Widget _identityFields(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final Color hintColor = isStandard
        ? scheme.onSurfaceVariant
        : ink.withValues(alpha: .62);
    final Color cursorColor = isStandard
        ? scheme.primary
        : Theme.of(context).colorScheme.primary;
    return LunaSurface(
      borderRadius: prism.AppCorner.xl,
      child: Column(
        children: [
          _field(
            key: LunaGroupEditorScreen.nameKey,
            controller: _name,
            label: '群名',
            maxLength: 64,
            ink: ink,
            hintColor: hintColor,
            cursorColor: cursorColor,
          ),
          const LunaGlassCardDivider(),
          _field(
            key: LunaGroupEditorScreen.announcementKey,
            controller: _announcement,
            label: '群公告',
            maxLength: 2000,
            maxLines: 4,
            ink: ink,
            hintColor: hintColor,
            cursorColor: cursorColor,
          ),
        ],
      ),
    );
  }

  Widget _field({
    required Key key,
    required TextEditingController controller,
    required String label,
    required int maxLength,
    required Color ink,
    required Color hintColor,
    required Color cursorColor,
    int maxLines = 1,
  }) => TextField(
    key: key,
    controller: controller,
    enabled: !_saving,
    cursorColor: cursorColor,
    contextMenuBuilder: buildLunaTextMenu,
    keyboardType: maxLines == 1 ? TextInputType.text : TextInputType.multiline,
    minLines: 1,
    maxLines: maxLines,
    inputFormatters: [LengthLimitingTextInputFormatter(maxLength)],
    style: TextStyle(color: ink, fontSize: 15.5, height: 1.4),
    decoration: InputDecoration(
      isDense: true,
      border: InputBorder.none,
      contentPadding: const EdgeInsets.symmetric(horizontal: 18, vertical: 15),
      hintText: label,
      hintStyle: TextStyle(color: hintColor),
    ),
  );
}

class _GroupConfirmButton extends StatelessWidget {
  const _GroupConfirmButton({
    required this.enabled,
    required this.label,
    required this.onTap,
  });

  final bool enabled;
  final String label;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final accent = isStandard
        ? scheme.primary
        : Theme.of(context).colorScheme.primary;
    final onAccent = isStandard ? scheme.onPrimary : LunaColors.onFill(accent);
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final duration = LunaGlassMotion.shortDuration(context);
    return Semantics(
      key: LunaGroupEditorScreen.confirmKey,
      label: label,
      button: true,
      enabled: enabled,
      onTap: enabled ? onTap : null,
      excludeSemantics: true,
      child: IgnorePointer(
        ignoring: !enabled,
        child: AnimatedOpacity(
          duration: duration,
          curve: LunaGlassMotion.ease,
          opacity: enabled ? 1 : .48,
          child: LiquidGlassCircleButton(
            onTap: onTap,
            motion: LiquidButtonMotion.composeJelly,
            child: AnimatedContainer(
              duration: duration,
              curve: LunaGlassMotion.ease,
              width: 32,
              height: 32,
              decoration: BoxDecoration(
                color: enabled ? accent : accent.withValues(alpha: 0),
                shape: BoxShape.circle,
              ),
              child: Center(
                child: LunaGlyph.check(
                  size: 17,
                  color: enabled ? onAccent : ink,
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _RoleRow extends StatelessWidget {
  const _RoleRow({
    super.key,
    required this.role,
    required this.selected,
    required this.atLimit,
    required this.onTap,
  });

  final _RoleOption role;
  final bool selected;
  final bool atLimit;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color ink = LunaBackdropStyle.glassForegroundOf(context);
    final Color accent = Theme.of(context).colorScheme.primary;
    final Color onAccent = isStandard && accent == scheme.primary
        ? scheme.onPrimary
        : LunaColors.onFill(accent);
    final Color rowFill = selected
        ? (isStandard
              ? scheme.primaryContainer.withValues(
                  alpha: scheme.brightness == Brightness.dark ? 0.52 : 0.72,
                )
              : accent.withValues(alpha: .14))
        : (isStandard
              ? LunaSurface.tonalFillOf(context)
              : const Color(0x00000000));
    final Color checkBorder = selected
        ? accent
        : (isStandard
              ? scheme.outlineVariant.withValues(alpha: atLimit ? 0.25 : 0.75)
              : ink.withValues(alpha: atLimit ? .18 : .37));
    final duration = LunaGlassMotion.shortDuration(context);
    return Padding(
      padding: const EdgeInsets.only(bottom: 6),
      child: Semantics(
        key: LunaGroupEditorScreen.roleKey(role.cardId),
        label: role.name,
        button: true,
        enabled: onTap != null,
        selected: selected,
        onTap: onTap,
        excludeSemantics: true,
        child: prism.PressSurface(
          fill: rowFill,
          shape: prism.AppShape.all(prism.AppCorner.xl),
          inkColor: ink,
          selected: selected,
          inert: onTap == null,
          showsHover: onTap != null,
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
          onPressed: onTap,
          child: Row(
            spacing: 13,
            children: [
              LunaCharacterAvatar(
                cardId: role.cardId,
                displayName: role.name,
                avatarPath: role.avatarPath,
                size: 43,
                adaptiveMonogram: true,
              ),
              Expanded(
                child: Text(
                  role.name,
                  style: TextStyle(
                    color: selected && isStandard
                        ? scheme.onPrimaryContainer
                        : ink,
                    fontSize: 16,
                    fontWeight: FontWeight.w600,
                  ),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              AnimatedContainer(
                key: ValueKey('luna_group_selection_${role.cardId}'),
                duration: duration,
                curve: LunaGlassMotion.ease,
                height: 23,
                width: 23,
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: accent.withValues(alpha: selected ? 1 : 0),
                  border: Border.all(color: checkBorder, width: 1.4),
                ),
                child: AnimatedOpacity(
                  opacity: selected ? 1 : 0,
                  duration: duration,
                  curve: LunaGlassMotion.ease,
                  child: AnimatedScale(
                    scale: selected ? 1 : .80,
                    duration: duration,
                    curve: LunaGlassMotion.ease,
                    child: Center(
                      child: LunaGlyph.check(size: 13, color: onAccent),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
