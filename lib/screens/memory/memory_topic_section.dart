import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/memory/memory_style.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

class MemoryRecentSection extends StatelessWidget {
  const MemoryRecentSection({
    super.key,
    required this.expanded,
    required this.items,
    required this.busy,
    required this.onToggle,
    required this.onRemove,
  });

  final bool expanded;
  final List<RecentMemoryBackgroundDto> items;
  final bool busy;
  final VoidCallback onToggle;
  final ValueChanged<RecentMemoryBackgroundDto> onRemove;

  @override
  Widget build(BuildContext context) {
    final Color muted = memoryMuted(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        LunaSurface(
          borderRadius: prism.AppCorner.xl,
          onTap: () {
            HapticFeedback.selectionClick();
            onToggle();
          },
          padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 14),
          child: Semantics(
            expanded: expanded,
            child: Row(
              children: [
                Expanded(child: Text('近期语境', style: memorySectionStyle(context))),
                LunaGlyph.expand(expanded: expanded, color: muted),
              ],
            ),
          ),
        ),
        LunaGlassReveal(
          child: !expanded
              ? null
              : Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: LunaSurface(
                    borderRadius: prism.AppCorner.xl,
                    child: items.isEmpty
                        ? Padding(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 18,
                              vertical: 14,
                            ),
                            child: Text(
                              '暂无近期语境',
                              style: TextStyle(color: muted),
                            ),
                          )
                        : Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              for (final (index, bg) in items.indexed) ...[
                                if (index != 0) const LunaGlassCardDivider(),
                                Padding(
                                  padding: const EdgeInsets.fromLTRB(
                                    16,
                                    8,
                                    4,
                                    8,
                                  ),
                                  child: Row(
                                    children: [
                                      Expanded(
                                        child: SelectableText(
                                          bg.text,
                                          style: memoryBodyStyle(context),
                                          contextMenuBuilder: buildLunaTextMenu,
                                        ),
                                      ),
                                      IconButton(
                                        tooltip: '删除这段语境',
                                        onPressed: busy
                                            ? null
                                            : () => onRemove(bg),
                                        icon: LunaGlyph.trash(
                                          size: 17,
                                          color: muted,
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                              ],
                            ],
                          ),
                  ),
                ),
        ),
      ],
    );
  }
}
