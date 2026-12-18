import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_reply_excerpt.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

class LunaGroupSearchScreen extends StatefulWidget {
  const LunaGroupSearchScreen({super.key, required this.details});

  final GroupDetailsDto details;

  static const inputKey = Key('luna_group_search_input');

  @override
  State<LunaGroupSearchScreen> createState() => _LunaGroupSearchScreenState();
}

class _LunaGroupSearchScreenState extends State<LunaGroupSearchScreen> {
  final _scroll = ScrollController();
  final _query = TextEditingController();
  Timer? _debounce;
  String? _sender;
  int _revision = 0;
  List<GroupMessageDto>? _results;

  void _scheduleSearch({bool immediate = false}) {
    _debounce?.cancel();
    final revision = ++_revision;
    final query = _query.text.trim();
    final sender = _sender;
    if (_results != null) setState(() => _results = null);
    if (query.isEmpty && sender == null) return;
    _debounce = Timer(Duration(milliseconds: immediate ? 0 : 180), () async {
      try {
        final results = await LunaGroupBridge.searchMessages(
          widget.details.group.groupId,
          query,
          senderCardId: sender,
        );
        if (!mounted || revision != _revision) return;
        if (_scroll.hasClients) _scroll.jumpTo(0);
        setState(() => _results = results);
      } catch (_) {
        if (mounted && revision == _revision) {
          showLunaToast(context, '暂时无法查找聊天记录', isError: true);
        }
      }
    });
  }

  @override
  void dispose() {
    _debounce?.cancel();
    _scroll.dispose();
    _query.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => LunaSettingsPage(
    screenKey: const Key('luna_group_search_screen'),
    controller: _scroll,
    adaptiveGlass: true,
    header: LunaGlassPageHeader(
      title: _results?.isEmpty == true ? '没有找到消息' : '查找聊天记录',
      onBack: () => Navigator.of(context).maybePop(),
    ),
    buildChildren: (context) {
      final bool isStandard =
          LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
      final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
      final ink = LunaBackdropStyle.glassForegroundOf(context);
      final results = _results;
      return [
        LunaSurface(
          borderRadius: prism.AppCorner.xl,
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 3),
          child: TextField(
            key: LunaGroupSearchScreen.inputKey,
            controller: _query,
            textInputAction: TextInputAction.search,
            cursorColor: isStandard
                ? scheme.primary
                : Theme.of(context).colorScheme.primary,
            contextMenuBuilder: buildLunaTextMenu,
            onChanged: (_) => _scheduleSearch(),
            onSubmitted: (_) => _scheduleSearch(immediate: true),
            style: TextStyle(color: ink, fontSize: 16),
            decoration: InputDecoration(
              hintText: '搜索',
              hintStyle: TextStyle(
                color: isStandard
                    ? scheme.onSurfaceVariant
                    : ink.withValues(alpha: .55),
              ),
              icon: LunaGlyph.search(
                color: isStandard ? scheme.onSurfaceVariant : ink,
              ),
              border: InputBorder.none,
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(vertical: 12),
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              spacing: 8,
              children: [
                _filter(context, '全部', null),
                for (final member in widget.details.members)
                  _filter(context, member.nickname, member.cardId),
              ],
            ),
          ),
        ),
        AnimatedSwitcher(
          duration: LunaGlassMotion.shortDuration(context),
          switchInCurve: LunaGlassMotion.ease,
          switchOutCurve: LunaGlassMotion.ease,
          child: results == null || results.isEmpty
              ? const SizedBox.shrink()
              : LunaSurface(
                  key: ValueKey(results),
                  borderRadius: prism.AppCorner.xl,
                  child: Column(
                    children: [
                      for (final (index, row) in results.indexed) ...[
                        if (index != 0) const LunaGlassCardDivider(),
                        _result(context, row),
                      ],
                    ],
                  ),
                ),
        ),
      ];
    },
  );

  Widget _filter(BuildContext context, String name, String? id) {
    final selected = id == _sender;
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final accent = LunaColors.accentOnGlass(
      context,
      Theme.of(context).colorScheme.primary,
    );
    final Color fill = isStandard
        ? (selected
              ? scheme.primaryContainer
              : LunaSurface.tonalFillOf(context))
        : (selected
              ? accent.withValues(alpha: .15)
              : ink.withValues(alpha: .06));
    final Color labelColor = isStandard
        ? (selected ? scheme.onPrimaryContainer : scheme.onSurfaceVariant)
        : (selected ? accent : ink);
    return Semantics(
      selected: selected,
      button: true,
      child: prism.PressSurface(
        fill: fill,
        shape: prism.AppShape.full,
        selected: selected,
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 9),
        onPressed: () {
          if (selected) return;
          HapticFeedback.selectionClick();
          setState(() => _sender = id);
          _scheduleSearch(immediate: true);
        },
        child: Text(
          name,
          style: TextStyle(
            color: labelColor,
            fontSize: 13.5,
            fontWeight: selected ? FontWeight.w600 : FontWeight.w500,
          ),
        ),
      ),
    );
  }

  Widget _result(BuildContext context, GroupMessageDto row) {
    var message = LunaGroupBridge.toChatMessage(row);
    if (message.isUser) {
      message = message.copyWith(senderName: widget.details.effectiveUserName);
    }
    return prism.PressSurface(
      key: ValueKey('luna_group_search_${row.messageId}'),
      fill: const Color(0x00000000),
      shape: const RoundedRectangleBorder(),
      inkColor: LunaBackdropStyle.glassForegroundOf(context),
      padding: const EdgeInsets.symmetric(horizontal: 15, vertical: 14),
      onPressed: () {
        HapticFeedback.selectionClick();
        Navigator.of(context).pop(row.messageId);
      },
      child: Align(
        alignment: Alignment.centerLeft,
        child: LunaReplyExcerpt(source: message),
      ),
    );
  }
}
