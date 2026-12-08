import 'package:flutter/material.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_icons.dart';

/// Up to nine member avatars arranged in a rounded, centered collage.
class LunaGroupAvatar extends StatelessWidget {
  const LunaGroupAvatar({
    super.key,
    required this.members,
    this.size = 50.0,
    this.label,
  });

  final List<GroupMemberDto> members;
  final double size;
  final String? label;

  @override
  Widget build(BuildContext context) {
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final surface =
        LunaBackdropStyle.solidColorOf(context) ??
        Theme.of(context).colorScheme.surface;
    final visible = members.take(9).toList(growable: false);
    return Semantics(
      label: label,
      image: label != null,
      excludeSemantics: true,
      child: SizedBox.square(
        dimension: size,
        child: DecoratedBox(
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(size * .24),
            border: Border.all(color: ink.withValues(alpha: .13), width: .65),
            color: Color.alphaBlend(ink.withValues(alpha: .10), surface),
          ),
          child: visible.isEmpty
              ? Center(
                  child: LunaGlyph.groupChat(size: size * .48, color: ink),
                )
              : ValueListenableBuilder(
                  valueListenable: LunaRustBridge.personaLibrary,
                  builder: (_, _, _) => _collage(visible),
                ),
        ),
      ),
    );
  }

  Widget _collage(List<GroupMemberDto> visible) {
    final columns = switch (visible.length) {
      1 => 1,
      < 5 => 2,
      _ => 3,
    };
    final gap = size * .038;
    final inset = size * .085;
    final tile = (size - 2 * inset - (columns - 1) * gap) / columns;
    final firstLine = ((visible.length - 1) % columns) + 1;
    return Center(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        spacing: gap,
        children: [
          _row(visible.take(firstLine), tile, gap),
          for (var start = firstLine; start < visible.length; start += columns)
            _row(visible.skip(start).take(columns), tile, gap),
        ],
      ),
    );
  }

  Widget _row(Iterable<GroupMemberDto> members, double tile, double gap) => Row(
    mainAxisSize: MainAxisSize.min,
    spacing: gap,
    children: [for (final member in members) _memberAvatar(member, tile)],
  );

  Widget _memberAvatar(GroupMemberDto member, double tile) {
    final card = LunaRustBridge.characterCard(member.cardId);
    return LunaCharacterAvatar(
      key: ValueKey(member.cardId),
      cardId: member.cardId,
      displayName: card?.displayName ?? member.nickname,
      avatarPath: card?.avatarPath ?? '',
      size: tile,
      cornerRadius: tile * .23,
      adaptiveMonogram: card == null,
    );
  }
}
