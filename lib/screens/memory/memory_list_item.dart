import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/memory/memory_style.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

class MemorySearchBar extends StatelessWidget {
  const MemorySearchBar({
    super.key,
    required this.controller,
    required this.onQueryChanged,
  });

  final TextEditingController controller;
  final ValueChanged<String> onQueryChanged;

  static const searchInputKey = Key('luna_memory_search_input');

  @override
  Widget build(BuildContext context) {
    final bool isStandard = LunaSurface.isStandardOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color ink = LunaBackdropStyle.glassForegroundOf(context);
    final Color muted = memoryMuted(context);
    return LunaSurface(
      borderRadius: prism.AppCorner.xl,
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 3),
      child: TextField(
        key: searchInputKey,
        controller: controller,
        textInputAction: TextInputAction.search,
        cursorColor: isStandard
            ? scheme.primary
            : Theme.of(context).colorScheme.primary,
        contextMenuBuilder: buildLunaTextMenu,
        onChanged: onQueryChanged,
        style: TextStyle(color: ink, fontSize: 15),
        decoration: InputDecoration(
          hintText: '搜索记忆',
          hintStyle: TextStyle(color: muted),
          icon: LunaGlyph.search(color: muted, size: 18),
          border: InputBorder.none,
        ),
      ),
    );
  }
}

class MemoryStreamHeader extends StatelessWidget {
  const MemoryStreamHeader({
    super.key,
    required this.searchToggleKey,
    required this.showSearchBar,
    required this.isEmpty,
    required this.filtering,
    required this.controller,
    required this.onToggleSearch,
    required this.onQueryChanged,
  });

  final Key searchToggleKey;
  final bool showSearchBar;
  final bool isEmpty;
  final bool filtering;
  final TextEditingController controller;
  final VoidCallback onToggleSearch;
  final ValueChanged<String> onQueryChanged;

  @override
  Widget build(BuildContext context) {
    final Color muted = memoryCanvasMuted(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(8, 20, 2, 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(
                child: Text('记忆流', style: memoryCanvasSectionStyle(context)),
              ),
              IconButton(
                key: searchToggleKey,
                tooltip: showSearchBar ? '收起搜索' : '搜索记忆',
                constraints: const BoxConstraints.tightFor(width: 36, height: 36),
                padding: EdgeInsets.zero,
                visualDensity: VisualDensity.compact,
                onPressed: onToggleSearch,
                icon: showSearchBar
                    ? LunaGlyph.close(size: 16.5, color: muted)
                    : LunaGlyph.search(size: 17, color: muted),
              ),
            ],
          ),
          LunaGlassReveal(
            child: showSearchBar
                ? Padding(
                    padding: const EdgeInsets.only(top: 10, right: 6),
                    child: MemorySearchBar(
                      controller: controller,
                      onQueryChanged: onQueryChanged,
                    ),
                  )
                : null,
          ),
          if (isEmpty)
            Padding(
              padding: const EdgeInsets.only(top: 10, right: 6),
              child: LunaSurface(
                borderRadius: prism.AppCorner.lg,
                padding: const EdgeInsets.symmetric(
                  horizontal: 16,
                  vertical: 14,
                ),
                child: Text(
                  filtering ? '没有匹配的记忆' : '暂无记忆',
                  style: TextStyle(color: memoryMuted(context)),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class MemoryListItem extends StatelessWidget {
  const MemoryListItem({
    super.key,
    required this.entry,
    required this.busy,
    required this.onEdit,
    required this.onToggleArchive,
    required this.onTogglePin,
  });

  final MemoryEntryDto entry;
  final bool busy;
  final VoidCallback onEdit;
  final ValueChanged<bool> onToggleArchive;
  final VoidCallback onTogglePin;

  String? _scopeLabel() {
    if (entry.sourceScope.startsWith('group:')) {
      final String? groupName = entry.sourceGroupName?.trim();
      return (groupName != null && groupName.isNotEmpty) ? groupName : '群聊';
    }
    if (entry.sharedGroupCount > 0) return '已共享';
    return null;
  }

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color ink = LunaBackdropStyle.glassForegroundOf(context);
    final Color muted = memoryMuted(context);
    final String? scopeLabel = _scopeLabel();
    final compact = const BoxConstraints.tightFor(width: 34, height: 34);

    return LunaSurface(
      borderRadius: prism.AppCorner.lg,
      child: prism.PressSurface(
        key: ValueKey(entry.id),
        fill: const Color(0x00000000),
        shape: prism.AppShape.all(prism.AppCorner.lg),
        inkColor: ink,
        inert: busy,
        showsHover: !busy,
        onPressed: busy
            ? null
            : () {
                HapticFeedback.selectionClick();
                onEdit();
              },
        child: Padding(
          padding: const EdgeInsets.fromLTRB(15, 11, 6, 11),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.center,
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(entry.content, style: memoryBodyStyle(context)),
                    if (scopeLabel != null)
                      Padding(
                        padding: const EdgeInsets.only(top: 3),
                        child: Text(
                          scopeLabel,
                          style: TextStyle(color: muted, fontSize: 12),
                        ),
                      ),
                  ],
                ),
              ),
              const SizedBox(width: 4),
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  if (entry.activation != MemoryActivation.active)
                    IconButton(
                      constraints: compact,
                      padding: EdgeInsets.zero,
                      visualDensity: VisualDensity.compact,
                      tooltip: entry.pendingReview
                          ? '确认变更'
                          : entry.activation == MemoryActivation.archived
                          ? '移出归档'
                          : '激活记忆',
                      onPressed: busy ? null : () => onToggleArchive(false),
                      icon: entry.pendingReview
                          ? LunaGlyph.check(size: 16.5, color: muted)
                          : entry.activation == MemoryActivation.archived
                          ? LunaGlyph.unarchive(size: 16.5, color: muted)
                          : LunaGlyph.pulseBolt(size: 16.5, color: muted),
                    ),
                  if (entry.activation != MemoryActivation.archived)
                    IconButton(
                      constraints: compact,
                      padding: EdgeInsets.zero,
                      visualDensity: VisualDensity.compact,
                      tooltip: '归档记忆',
                      onPressed: busy ? null : () => onToggleArchive(true),
                      icon: LunaGlyph.archive(size: 16.5, color: muted),
                    ),
                  if (!entry.pendingReview)
                    IconButton(
                      constraints: compact,
                      padding: EdgeInsets.zero,
                      visualDensity: VisualDensity.compact,
                      tooltip: entry.pinned ? '取消置顶' : '置顶记忆',
                      onPressed: busy
                          ? null
                          : () {
                              HapticFeedback.selectionClick();
                              onTogglePin();
                            },
                      icon: LunaGlyph.pin(
                        size: 16.5,
                        color: entry.pinned
                            ? (isStandard ? scheme.primary : ink)
                            : muted,
                        filled: entry.pinned,
                      ),
                    ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}
