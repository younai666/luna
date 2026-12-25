import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/chat_source.dart';
import 'package:luna/screens/memory/memory_style.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_text_editor.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';

typedef ResolvePendingReviewCallback =
    Future<bool> Function(
      MemoryEntryDto entry, {
      required bool accept,
      String? editedContent,
    });

class MemoryConflictBanner extends StatelessWidget {
  const MemoryConflictBanner({
    super.key,
    required this.cardId,
    required this.entries,
    required this.busy,
    required this.onResolve,
  });

  final String cardId;
  final List<MemoryEntryDto> entries;
  final bool busy;
  final ResolvePendingReviewCallback onResolve;

  static const bannerKey = Key('luna_memory_conflict_banner');

  @override
  Widget build(BuildContext context) {
    if (entries.isEmpty) return const SizedBox.shrink();
    final Color ink = LunaBackdropStyle.glassForegroundOf(context);
    final Color muted = memoryMuted(context);
    return LunaSurface(
      key: bannerKey,
      borderRadius: prism.AppCorner.xl,
      onTap: busy
          ? null
          : () {
              HapticFeedback.selectionClick();
              _openReviewSheet(context);
            },
      padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 14),
      child: Row(
        children: [
          Expanded(
            child: Text(
              '待确认变更（${entries.length}）',
              style: TextStyle(
                color: ink,
                fontSize: 15,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          LunaGlyph.chevronRight(color: muted),
        ],
      ),
    );
  }

  Future<void> _openReviewSheet(BuildContext context) async {
    await showLunaPrismSnapSheet<void>(
      context: context,
      builder: (sheetContext, _) => _PendingReviewSheet(
        cardId: cardId,
        entries: entries,
        onResolve: onResolve,
      ),
    );
  }
}

class _PendingReviewSheet extends StatefulWidget {
  const _PendingReviewSheet({
    required this.cardId,
    required this.entries,
    required this.onResolve,
  });

  final String cardId;
  final List<MemoryEntryDto> entries;
  final ResolvePendingReviewCallback onResolve;

  @override
  State<_PendingReviewSheet> createState() => _PendingReviewSheetState();
}

class _PendingReviewSheetState extends State<_PendingReviewSheet> {
  late final List<MemoryEntryDto> _remaining = widget.entries.toList();
  int _index = 0;
  NoteDetailDto? _detail;
  bool _loadingDetail = false;
  bool _citationExpanded = false;
  bool _submitting = false;

  MemoryEntryDto get _current => _remaining[_index.clamp(0, _remaining.length - 1)];

  @override
  void initState() {
    super.initState();
    _loadDetail();
  }

  Future<void> _loadDetail() async {
    if (_remaining.isEmpty || !LunaRustBridge.hasMemoryStorage) return;
    final entry = _current;
    setState(() {
      _loadingDetail = true;
      _detail = null;
      _citationExpanded = false;
    });
    try {
      final detail = await LunaRustBridge.loadMemoryDetail(
        cardId: widget.cardId,
        entryId: entry.id,
      );
      if (mounted && _remaining.isNotEmpty && _current.id == entry.id) {
        setState(() => _detail = detail);
      }
    } catch (_) {
      // Fall back to entry.previousContent when detail lookup fails.
    } finally {
      if (mounted) setState(() => _loadingDetail = false);
    }
  }

  Future<void> _handleDecision({
    required bool accept,
    String? editedContent,
  }) async {
    if (_submitting || _remaining.isEmpty) return;
    final entry = _current;
    setState(() => _submitting = true);
    try {
      final applied = await widget.onResolve(
        entry,
        accept: accept,
        editedContent: editedContent,
      );
      if (!mounted || !applied) return;
      setState(() {
        _remaining.removeWhere((item) => item.id == entry.id);
        if (_index >= _remaining.length) _index = 0;
      });
      if (_remaining.isEmpty) {
        Navigator.of(context).pop();
      } else {
        await _loadDetail();
      }
    } finally {
      if (mounted) setState(() => _submitting = false);
    }
  }

  Future<void> _editAndAccept() async {
    final entry = _current;
    final edited = await showLunaGlassTextEditor(
      context,
      title: '编辑后采用',
      initialText: entry.editableContent,
      limit: 180,
      maxLines: 5,
    );
    if (edited == null || edited.trim().isEmpty || !mounted) return;
    await _handleDecision(accept: true, editedContent: edited.trim());
  }

  @override
  Widget build(BuildContext context) {
    if (_remaining.isEmpty) return const SizedBox.shrink();
    final entry = _current;
    final String? previous = _detail?.previous ?? entry.previousContent;
    final Color muted = memoryMuted(context);
    final Color ink = LunaBackdropStyle.glassForegroundOf(context);
    final detail = _detail;

    return LunaPrismSheetContent(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  _remaining.length > 1
                      ? '待确认变更（${_index + 1} / ${_remaining.length}）'
                      : '待确认变更',
                  style: memorySectionStyle(context),
                ),
              ),
              if (_remaining.length > 1)
                IconButton(
                  tooltip: '下一条',
                  onPressed: _submitting
                      ? null
                      : () {
                          setState(() {
                            _index = (_index + 1) % _remaining.length;
                          });
                          _loadDetail();
                        },
                  icon: LunaGlyph.chevronRight(color: muted),
                ),
            ],
          ),
          const SizedBox(height: 12),
          LunaSurface(
            borderRadius: prism.AppCorner.lg,
            padding: const EdgeInsets.all(14),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  '原记忆',
                  style: TextStyle(
                    color: muted,
                    fontSize: 12.5,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: 6),
                Text(
                  previous ?? (_loadingDetail ? '读取中…' : '暂无原记忆内容'),
                  style: memoryBodyStyle(context),
                ),
              ],
            ),
          ),
          const SizedBox(height: 10),
          LunaSurface(
            borderRadius: prism.AppCorner.lg,
            padding: const EdgeInsets.all(14),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  '新内容',
                  style: TextStyle(
                    color: muted,
                    fontSize: 12.5,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: 6),
                Text(entry.content, style: memoryBodyStyle(context)),
              ],
            ),
          ),
          if (detail != null &&
              (detail.evidence != null ||
                  (detail.conversationId != null &&
                      detail.messageId != null))) ...[
            const SizedBox(height: 8),
            LunaSettingsRow(
              title: '查看原消息',
              icon: (color) => LunaGlyph.bubble(color: color),
              showChevron: true,
              onTap: () {
                if (detail.conversationId != null && detail.messageId != null) {
                  showChatSource(
                    context,
                    detail.conversationId!,
                    detail.messageId!,
                    title: '记忆来源',
                  );
                } else {
                  setState(() => _citationExpanded = !_citationExpanded);
                }
              },
            ),
            if (_citationExpanded && detail.evidence != null)
              Padding(
                padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
                child: Text(
                  '「${detail.evidence}」',
                  style: TextStyle(color: ink, fontSize: 14, height: 1.45),
                ),
              ),
          ],
          const SizedBox(height: 16),
          Wrap(
            alignment: WrapAlignment.end,
            spacing: 8,
            runSpacing: 8,
            children: [
              memoryActionButton(
                context,
                '保留原记忆',
                _submitting ? null : () => _handleDecision(accept: false),
              ),
              memoryActionButton(
                context,
                '编辑后采用',
                _submitting ? null : _editAndAccept,
              ),
              memoryActionButton(
                context,
                '确认替换',
                _submitting ? null : () => _handleDecision(accept: true),
                primary: true,
              ),
            ],
          ),
        ],
      ),
    );
  }
}
