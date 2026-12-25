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

  @override
  State<GroupMemoryScreen> createState() => _GroupMemoryScreenState();
}

class _GroupMemoryScreenState extends State<GroupMemoryScreen> {
  final _scroll = ScrollController();
  GroupMemoryVaultDto? _vault;
  bool _loadFailed = false;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final vault = await LunaRustBridge.loadGroupMemoryVault(widget.groupId);
      if (!mounted) return;
      setState(() {
        _vault = vault;
        _loadFailed = false;
      });
    } catch (_) {
      if (mounted) setState(() => _loadFailed = true);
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
    final vault = _vault;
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
            child: vault.lore.isEmpty
                ? _emptyRow(muted, '暂无群内记忆')
                : Column(
                    children: [
                      for (final (i, item) in vault.lore.indexed) ...[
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
                    ],
                  ),
          ),
          const SizedBox(height: 18),
          _sectionTitle(context, '成员印象'),
          LunaSurface(
            borderRadius: prism.AppCorner.xl,
            child: vault.relations.isEmpty
                ? _emptyRow(muted, '暂无成员印象')
                : Column(
                    children: [
                      for (final (i, item) in vault.relations.indexed) ...[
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
                    ],
                  ),
          ),
          const SizedBox(height: 18),
          _sectionTitle(context, '已共享的私聊记忆'),
          LunaSurface(
            borderRadius: prism.AppCorner.xl,
            child: vault.sharedNotes.isEmpty
                ? _emptyRow(muted, '暂无已共享的私聊记忆')
                : Column(
                    children: [
                      for (final (i, note) in vault.sharedNotes.indexed) ...[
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
                    ],
                  ),
          ),
        ];
      },
    );
  }

  Widget _sectionTitle(BuildContext context, String label) => Padding(
    padding: const EdgeInsets.fromLTRB(8, 0, 8, 8),
    child: Text(label, style: memoryCanvasSectionStyle(context)),
  );

  Widget _emptyRow(Color muted, String label) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
    child: Text(label, style: TextStyle(color: muted, fontSize: 14)),
  );
}
