import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';

import 'package:luna/screens/memory/memory_style.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';

class GroupMemoryScreen extends StatefulWidget {
  const GroupMemoryScreen({
    super.key,
    required this.groupId,
    this.groupName,
  });

  final String groupId;
  final String? groupName;

  static const screenKey = Key('luna_group_memory_screen');
  static const loreMoreKey = Key('luna_group_lore_more');
  static const relationsMoreKey = Key('luna_group_relations_more');
  static const sharedMoreKey = Key('luna_group_shared_more');
  static const int pageSize = 50;

  @override
  State<GroupMemoryScreen> createState() => _GroupMemoryScreenState();
}

class _GroupMemoryScreenState extends State<GroupMemoryScreen> {
  final _scroll = ScrollController();
  GroupMemoryPageDto? _page;
  List<GroupLoreDto> _lore = const [];
  List<GroupRelationDto> _relations = const [];
  List<GroupSharedNoteDto> _sharedNotes = const [];
  bool _loadFailed = false;
  bool _busy = false;
  bool _loadingLore = false;
  bool _loadingRelations = false;
  bool _loadingShared = false;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final page = await LunaRustBridge.loadGroupMemoryVaultPage(
        widget.groupId,
        loreLimit: math.max(_lore.length, GroupMemoryScreen.pageSize).clamp(
          GroupMemoryScreen.pageSize,
          200,
        ),
        relationsLimit:
            math.max(_relations.length, GroupMemoryScreen.pageSize).clamp(
              GroupMemoryScreen.pageSize,
              200,
            ),
        sharedLimit:
            math.max(_sharedNotes.length, GroupMemoryScreen.pageSize).clamp(
              GroupMemoryScreen.pageSize,
              200,
            ),
      );
      if (!mounted) return;
      setState(() {
        _page = page;
        _lore = page.lore;
        _relations = page.relations;
        _sharedNotes = page.sharedNotes;
        _loadFailed = false;
      });
    } catch (_) {
      if (mounted) setState(() => _loadFailed = true);
    }
  }

  Future<void> _loadMoreLore() async {
    final page = _page;
    if (page == null || !page.loreHasMore || _loadingLore || _busy) return;
    setState(() => _loadingLore = true);
    try {
      final next = await LunaRustBridge.loadGroupMemoryVaultPage(
        widget.groupId,
        loreOffset: _lore.length,
        loreLimit: GroupMemoryScreen.pageSize,
        relationsLimit: 0,
        sharedLimit: 0,
      );
      if (!mounted) return;
      setState(() {
        final seen = {for (final item in _lore) item.loreId};
        _lore = [
          ..._lore,
          for (final item in next.lore)
            if (seen.add(item.loreId)) item,
        ];
        _page = GroupMemoryPageDto(
          groupId: page.groupId,
          lore: _lore,
          loreTotal: next.loreTotal,
          loreHasMore: next.loreHasMore,
          relations: _relations,
          relationsTotal: next.relationsTotal,
          relationsHasMore: page.relationsHasMore,
          sharedNotes: _sharedNotes,
          sharedNotesTotal: next.sharedNotesTotal,
          sharedNotesHasMore: page.sharedNotesHasMore,
        );
      });
    } catch (_) {
      if (mounted) showLunaToast(context, '无法加载更多群内记忆', isError: true);
    } finally {
      if (mounted) setState(() => _loadingLore = false);
    }
  }

  Future<void> _loadMoreRelations() async {
    final page = _page;
    if (page == null || !page.relationsHasMore || _loadingRelations || _busy) {
      return;
    }
    setState(() => _loadingRelations = true);
    try {
      final next = await LunaRustBridge.loadGroupMemoryVaultPage(
        widget.groupId,
        loreLimit: 0,
        relationsOffset: _relations.length,
        relationsLimit: GroupMemoryScreen.pageSize,
        sharedLimit: 0,
      );
      if (!mounted) return;
      setState(() {
        final seen = {
          for (final item in _relations) (item.fromCardId, item.toCardId),
        };
        _relations = [
          ..._relations,
          for (final item in next.relations)
            if (seen.add((item.fromCardId, item.toCardId))) item,
        ];
        _page = GroupMemoryPageDto(
          groupId: page.groupId,
          lore: _lore,
          loreTotal: next.loreTotal,
          loreHasMore: page.loreHasMore,
          relations: _relations,
          relationsTotal: next.relationsTotal,
          relationsHasMore: next.relationsHasMore,
          sharedNotes: _sharedNotes,
          sharedNotesTotal: next.sharedNotesTotal,
          sharedNotesHasMore: page.sharedNotesHasMore,
        );
      });
    } catch (_) {
      if (mounted) showLunaToast(context, '无法加载更多成员印象', isError: true);
    } finally {
      if (mounted) setState(() => _loadingRelations = false);
    }
  }

  Future<void> _loadMoreShared() async {
    final page = _page;
    if (page == null || !page.sharedNotesHasMore || _loadingShared || _busy) {
      return;
    }
    setState(() => _loadingShared = true);
    try {
      final next = await LunaRustBridge.loadGroupMemoryVaultPage(
        widget.groupId,
        loreLimit: 0,
        relationsLimit: 0,
        sharedOffset: _sharedNotes.length,
        sharedLimit: GroupMemoryScreen.pageSize,
      );
      if (!mounted) return;
      setState(() {
        final seen = {
          for (final item in _sharedNotes) (item.cardId, item.noteId),
        };
        _sharedNotes = [
          ..._sharedNotes,
          for (final item in next.sharedNotes)
            if (seen.add((item.cardId, item.noteId))) item,
        ];
        _page = GroupMemoryPageDto(
          groupId: page.groupId,
          lore: _lore,
          loreTotal: next.loreTotal,
          loreHasMore: page.loreHasMore,
          relations: _relations,
          relationsTotal: next.relationsTotal,
          relationsHasMore: page.relationsHasMore,
          sharedNotes: _sharedNotes,
          sharedNotesTotal: next.sharedNotesTotal,
          sharedNotesHasMore: next.sharedNotesHasMore,
        );
      });
    } catch (_) {
      if (mounted) showLunaToast(context, '无法加载更多共享记忆', isError: true);
    } finally {
      if (mounted) setState(() => _loadingShared = false);
    }
  }

  Future<void> _deleteLore(GroupLoreDto item) async {
    if (_busy) return;
    final ok = await showLunaDestructiveConfirmation(
      context,
      title: '删除这条群内记忆？',
      confirmLabel: '删除',
    );
    if (!ok || !mounted) return;
    setState(() => _busy = true);
    try {
      await LunaRustBridge.removeGroupLore(
        groupId: widget.groupId,
        loreId: item.loreId,
      );
      await _load();
    } catch (_) {
      if (mounted) showLunaToast(context, '无法删除群内记忆', isError: true);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _deleteRelation(GroupRelationDto item) async {
    if (_busy) return;
    final ok = await showLunaDestructiveConfirmation(
      context,
      title: '删除这条成员印象？',
      confirmLabel: '删除',
    );
    if (!ok || !mounted) return;
    setState(() => _busy = true);
    try {
      await LunaRustBridge.removeGroupRelation(
        groupId: widget.groupId,
        fromCardId: item.fromCardId,
        toCardId: item.toCardId,
      );
      await _load();
    } catch (_) {
      if (mounted) showLunaToast(context, '无法删除成员印象', isError: true);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _revokeSharedNote(GroupSharedNoteDto note) async {
    if (_busy) return;
    final ok = await showLunaDestructiveConfirmation(
      context,
      title: '撤销共享到本群？',
      confirmLabel: '撤销',
    );
    if (!ok || !mounted) return;
    setState(() => _busy = true);
    try {
      final detail = await LunaRustBridge.loadMemoryDetail(
        cardId: note.cardId,
        entryId: note.noteId,
      );
      final projection = detail.projection ?? note.summary;
      final remaining = [
        for (final g in detail.audience)
          if (g.allowed && g.groupId != widget.groupId) g.groupId,
      ];
      await LunaRustBridge.updateMemoryAudience(
        cardId: note.cardId,
        entryId: note.noteId,
        projection: projection,
        groups: remaining,
      );
      await _load();
    } catch (_) {
      if (mounted) showLunaToast(context, '无法撤销共享', isError: true);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final vault = _page;
    return LunaSettingsPage(
      screenKey: GroupMemoryScreen.screenKey,
      controller: _scroll,
      adaptiveGlass: true,
      header: LunaGlassPageHeader(
        title: '群聊记忆',
        onBack: () => Navigator.of(context).maybePop(),
      ),
      buildChildren: (context) {
        final Color muted = memoryMuted(context);
        final Color ink = LunaBackdropStyle.glassForegroundOf(context);
        if (_loadFailed) {
          return [
            LunaSurface(
              borderRadius: prism.AppCorner.xl,
              padding: const EdgeInsets.all(18),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text('无法读取群聊记忆', style: memoryBodyStyle(context)),
                  const SizedBox(height: 8),
                  memoryActionButton(context, '重试', _load),
                ],
              ),
            ),
          ];
        }
        if (vault == null) {
          return [
            LunaSurface(
              borderRadius: prism.AppCorner.xl,
              padding: const EdgeInsets.all(18),
              child: Center(
                child: SizedBox.square(
                  dimension: 18,
                  child: CircularProgressIndicator(
                    strokeWidth: 1.6,
                    color: muted,
                    semanticsLabel: '正在读取群聊记忆',
                  ),
                ),
              ),
            ),
          ];
        }

        return [
          _sectionTitle(context, '群内记忆'),
          LunaSurface(
            borderRadius: prism.AppCorner.xl,
            child: _lore.isEmpty
                ? _emptyRow(muted, '暂无群内记忆')
                : Column(
                    children: [
                      for (final (i, item) in _lore.indexed) ...[
                        if (i != 0) const LunaGlassCardDivider(),
                        Padding(
                          padding: const EdgeInsets.fromLTRB(16, 10, 4, 10),
                          child: Row(
                            children: [
                              Expanded(
                                child: Text(
                                  item.content,
                                  style: memoryBodyStyle(context),
                                ),
                              ),
                              IconButton(
                                tooltip: '删除群内记忆',
                                onPressed:
                                    _busy ? null : () => _deleteLore(item),
                                icon: LunaGlyph.trash(size: 17, color: muted),
                              ),
                            ],
                          ),
                        ),
                      ],
                      if (vault.loreHasMore) ...[
                        const LunaGlassCardDivider(),
                        _loadMoreRow(
                          context,
                          key: GroupMemoryScreen.loreMoreKey,
                          remaining: math.max(0, vault.loreTotal - _lore.length),
                          loading: _loadingLore,
                          onPressed: _busy ? null : _loadMoreLore,
                        ),
                      ],
                    ],
                  ),
          ),
          const SizedBox(height: 18),
          _sectionTitle(context, '成员印象'),
          LunaSurface(
            borderRadius: prism.AppCorner.xl,
            child: _relations.isEmpty
                ? _emptyRow(muted, '暂无成员印象')
                : Column(
                    children: [
                      for (final (i, item) in _relations.indexed) ...[
                        if (i != 0) const LunaGlassCardDivider(),
                        Padding(
                          padding: const EdgeInsets.fromLTRB(16, 10, 4, 10),
                          child: Row(
                            children: [
                              Expanded(
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    Text(
                                      '${item.fromName} → ${item.toName}',
                                      style: TextStyle(
                                        color: muted,
                                        fontSize: 12.5,
                                        fontWeight: FontWeight.w500,
                                      ),
                                    ),
                                    const SizedBox(height: 3),
                                    Text(
                                      item.impression,
                                      style: memoryBodyStyle(context),
                                    ),
                                  ],
                                ),
                              ),
                              IconButton(
                                tooltip: '删除成员印象',
                                onPressed: _busy
                                    ? null
                                    : () => _deleteRelation(item),
                                icon: LunaGlyph.trash(size: 17, color: muted),
                              ),
                            ],
                          ),
                        ),
                      ],
                      if (vault.relationsHasMore) ...[
                        const LunaGlassCardDivider(),
                        _loadMoreRow(
                          context,
                          key: GroupMemoryScreen.relationsMoreKey,
                          remaining: math.max(
                            0,
                            vault.relationsTotal - _relations.length,
                          ),
                          loading: _loadingRelations,
                          onPressed: _busy ? null : _loadMoreRelations,
                        ),
                      ],
                    ],
                  ),
          ),
          const SizedBox(height: 18),
          _sectionTitle(context, '已共享的私聊记忆'),
          LunaSurface(
            borderRadius: prism.AppCorner.xl,
            child: _sharedNotes.isEmpty
                ? _emptyRow(muted, '暂无已共享的私聊记忆')
                : Column(
                    children: [
                      for (final (i, note) in _sharedNotes.indexed) ...[
                        if (i != 0) const LunaGlassCardDivider(),
                        Padding(
                          padding: const EdgeInsets.fromLTRB(16, 10, 8, 10),
                          child: Row(
                            children: [
                              Expanded(
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    Text(
                                      note.cardName,
                                      style: TextStyle(
                                        color: muted,
                                        fontSize: 12.5,
                                        fontWeight: FontWeight.w500,
                                      ),
                                    ),
                                    const SizedBox(height: 3),
                                    Text(
                                      note.summary,
                                      style: TextStyle(
                                        color: ink,
                                        fontSize: 14.5,
                                        height: 1.45,
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                              const SizedBox(width: 8),
                              memoryActionButton(
                                context,
                                '撤销共享',
                                _busy ? null : () => _revokeSharedNote(note),
                              ),
                            ],
                          ),
                        ),
                      ],
                      if (vault.sharedNotesHasMore) ...[
                        const LunaGlassCardDivider(),
                        _loadMoreRow(
                          context,
                          key: GroupMemoryScreen.sharedMoreKey,
                          remaining: math.max(
                            0,
                            vault.sharedNotesTotal - _sharedNotes.length,
                          ),
                          loading: _loadingShared,
                          onPressed: _busy ? null : _loadMoreShared,
                        ),
                      ],
                    ],
                  ),
          ),
        ];
      },
    );
  }

  Widget _loadMoreRow(
    BuildContext context, {
    required Key key,
    required int remaining,
    required bool loading,
    required VoidCallback? onPressed,
  }) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
    child: Center(
      child: memoryActionButton(
        context,
        loading ? '正在加载…' : '加载更多（还有 $remaining 条）',
        loading ? null : onPressed,
        key: key,
      ),
    ),
  );

  Widget _sectionTitle(BuildContext context, String label) => Padding(
    padding: const EdgeInsets.fromLTRB(8, 0, 8, 8),
    child: Text(label, style: memoryCanvasSectionStyle(context)),
  );

  Widget _emptyRow(Color muted, String label) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
    child: Text(label, style: TextStyle(color: muted, fontSize: 14)),
  );
}
