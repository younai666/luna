import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/chat_source.dart';
import 'package:luna/screens/memory/memory_style.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

enum _DmSpeakerFilter {
  all('全部', null),
  user('我', 'user'),
  assistant('对方', 'assistant');

  const _DmSpeakerFilter(this.label, this.apiValue);
  final String label;
  final String? apiValue;
}

class DmChatSearchScreen extends StatefulWidget {
  const DmChatSearchScreen({
    super.key,
    required this.conversationId,
    required this.cardId,
    this.cardName,
  });

  final String conversationId;
  final String cardId;
  final String? cardName;

  static const screenKey = Key('luna_dm_chat_search_screen');
  static const inputKey = Key('luna_dm_chat_search_input');

  @override
  State<DmChatSearchScreen> createState() => _DmChatSearchScreenState();
}

class _DmChatSearchScreenState extends State<DmChatSearchScreen> {
  final _scroll = ScrollController();
  final _query = TextEditingController();
  Timer? _debounce;
  _DmSpeakerFilter _speaker = _DmSpeakerFilter.all;
  int _revision = 0;
  List<PrivateChatSearchHitDto>? _results;

  void _scheduleSearch({bool immediate = false}) {
    _debounce?.cancel();
    final revision = ++_revision;
    final query = _query.text.trim();
    final speaker = _speaker.apiValue;
    if (_results != null) setState(() => _results = null);
    if (query.isEmpty) return;
    _debounce = Timer(Duration(milliseconds: immediate ? 0 : 180), () async {
      try {
        final results = await LunaRustBridge.searchDmMessages(
          conversationId: widget.conversationId,
          cardId: widget.cardId,
          query: query,
          speakerFilter: speaker,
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
  Widget build(BuildContext context) {
    final String otherName =
        widget.cardName?.trim().isNotEmpty == true
        ? widget.cardName!.trim()
        : LunaRustBridge.displayNameFor(widget.cardId);

    return LunaSettingsPage(
      screenKey: DmChatSearchScreen.screenKey,
      controller: _scroll,
      adaptiveGlass: true,
      header: LunaGlassPageHeader(
        title: _results?.isEmpty == true ? '没有找到消息' : '查找聊天记录',
        onBack: () => Navigator.of(context).maybePop(),
      ),
      buildChildren: (context) {
        final bool isStandard = LunaSurface.isStandardOf(context);
        final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
        final ink = LunaBackdropStyle.glassForegroundOf(context);
        final muted = memoryMuted(context);
        final results = _results;

        return [
          LunaSurface(
            borderRadius: prism.AppCorner.xl,
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 3),
            child: TextField(
              key: DmChatSearchScreen.inputKey,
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
                hintStyle: TextStyle(color: muted),
                icon: LunaGlyph.search(color: muted),
                border: InputBorder.none,
              ),
            ),
          ),
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 12),
            child: LunaPrismSegmentedControl<_DmSpeakerFilter>(
              height: 38,
              inset: 3,
              segments: [
                for (final filter in _DmSpeakerFilter.values)
                  (filter, filter.label),
              ],
              value: _speaker,
              onChanged: (next) {
                if (next == _speaker) return;
                setState(() => _speaker = next);
                _scheduleSearch(immediate: true);
              },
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
                        for (final (index, hit) in results.indexed) ...[
                          if (index != 0) const LunaGlassCardDivider(),
                          _result(context, hit, otherName),
                        ],
                      ],
                    ),
                  ),
          ),
        ];
      },
    );
  }

  Widget _result(
    BuildContext context,
    PrivateChatSearchHitDto hit,
    String otherName,
  ) {
    final Color ink = LunaBackdropStyle.glassForegroundOf(context);
    final Color muted = memoryMuted(context);
    final String speaker = hit.isUser ? '我' : otherName;
    final String snippet = hit.content.replaceAll(RegExp(r'\s+'), ' ').trim();

    return prism.PressSurface(
      key: ValueKey('luna_dm_search_${hit.messageId}'),
      fill: const Color(0x00000000),
      shape: const RoundedRectangleBorder(),
      inkColor: ink,
      padding: const EdgeInsets.symmetric(horizontal: 15, vertical: 13),
      onPressed: () {
        HapticFeedback.selectionClick();
        showChatSource(
          context,
          hit.conversationId,
          hit.messageId,
          title: '聊天记录',
        );
      },
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  speaker,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: muted,
                    fontSize: 12.5,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ),
              if (hit.localDate.isNotEmpty)
                Text(
                  hit.localDate,
                  style: TextStyle(color: muted, fontSize: 12),
                ),
            ],
          ),
          const SizedBox(height: 4),
          Text(
            snippet,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(color: ink, fontSize: 14.5, height: 1.4),
          ),
        ],
      ),
    );
  }
}
