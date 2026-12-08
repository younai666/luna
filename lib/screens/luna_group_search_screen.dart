import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_reply_excerpt.dart';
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
  List<GroupMessageDto> _results = const [];

  void _scheduleSearch({bool immediate = false}) {
    _debounce?.cancel();
    final revision = ++_revision;
    final query = _query.text.trim();
    final sender = _sender;
    if (query.isEmpty && sender == null) {
      setState(() => _results = const []);
      return;
    }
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
      title: '查找聊天记录',
      onBack: () => Navigator.of(context).maybePop(),
    ),
    buildChildren: (context) {
      final ink = LunaBackdropStyle.glassForegroundOf(context);
      return [
        LiquidGlassCard(
          borderRadius: 22,
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 3),
          child: TextField(
            key: LunaGroupSearchScreen.inputKey,
            controller: _query,
            textInputAction: TextInputAction.search,
            contextMenuBuilder: buildLunaTextMenu,
            onChanged: (_) => _scheduleSearch(),
            onSubmitted: (_) => _scheduleSearch(immediate: true),
            style: TextStyle(color: ink, fontSize: 16),
            decoration: InputDecoration(
              hintText: '搜索',
              hintStyle: TextStyle(color: ink.withValues(alpha: .55)),
              icon: LunaGlyph.search(color: ink),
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
          child: _results.isEmpty
              ? const SizedBox.shrink()
              : LiquidGlassCard(
                  key: ValueKey(_results),
                  borderRadius: 22,
                  child: Column(
                    children: [
                      for (final (index, row) in _results.indexed) ...[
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
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final accent = LunaColors.accentOnGlass(
      context,
      Theme.of(context).colorScheme.primary,
    );
    return Semantics(
      selected: selected,
      child: LunaElasticPress(
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: () {
            if (selected) return;
            HapticFeedback.selectionClick();
            setState(() => _sender = id);
            _scheduleSearch(immediate: true);
          },
          child: AnimatedContainer(
            duration: LunaGlassMotion.shortDuration(context),
            curve: LunaGlassMotion.ease,
            padding: const EdgeInsets.symmetric(horizontal: 13, vertical: 9),
            decoration: BoxDecoration(
              color: selected
                  ? accent.withValues(alpha: .15)
                  : ink.withValues(alpha: .06),
              borderRadius: BorderRadius.circular(99),
            ),
            child: Text(name, style: TextStyle(color: selected ? accent : ink)),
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
    return LunaElasticPress(
      child: InkWell(
        key: ValueKey('luna_group_search_${row.messageId}'),
        onTap: () => Navigator.of(context).pop(row.messageId),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 15, vertical: 14),
          child: Align(
            alignment: Alignment.centerLeft,
            child: LunaReplyExcerpt(source: message),
          ),
        ),
      ),
    );
  }
}
