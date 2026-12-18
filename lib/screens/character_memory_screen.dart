import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/screens/chat_source.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_glass_switch.dart';
import 'package:luna/widgets/luna_liquid_droplet_button.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

part 'memory_transfer.dart';

Color _muted(BuildContext context) {
  if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
      LunaThemeScope.maybeOf(context) != null) {
    return prism.Theme.of(context).colorScheme.onSurfaceVariant;
  }
  return LunaBackdropStyle.glassForegroundOf(context).withAlpha(0xA8);
}

TextStyle _sectionStyle(BuildContext context) => TextStyle(
  color: LunaBackdropStyle.glassForegroundOf(context),
  fontSize: 16,
  fontWeight: FontWeight.w600,
);
TextStyle _memoryStyle(BuildContext context) => TextStyle(
  color: LunaBackdropStyle.glassForegroundOf(context),
  fontSize: 15,
  height: 1.55,
);

enum _MemoryGroup {
  pinned('置顶'),
  active('活跃'),
  faded('已淡化'),
  archived('已归档');

  const _MemoryGroup(this.label);
  final String label;

  static _MemoryGroup of(MemoryEntryDto entry) => entry.pinned
      ? pinned
      : switch (entry.activation) {
          MemoryActivation.active => active,
          MemoryActivation.faded => faded,
          MemoryActivation.archived => archived,
        };
}

class CharacterMemoryScreen extends StatefulWidget {
  const CharacterMemoryScreen({super.key, this.cardId});

  final String? cardId;

  static const Key screenKey = Key('luna_character_memory_screen');
  static const Key backButtonKey = Key('luna_memory_back');
  static const Key addButtonKey = Key('luna_memory_add');
  static const Key refreshSummaryKey = Key('luna_memory_refresh_summary');
  static const Key editSummaryKey = Key('luna_memory_edit_summary');
  static const Key summaryCardKey = Key('luna_memory_summary_card');
  static const Key moreMenuKey = Key('luna_memory_more');
  static const Key clearAllKey = Key('luna_memory_clear_all');

  @override
  State<CharacterMemoryScreen> createState() => _CharacterMemoryScreenState();
}

class _CharacterMemoryScreenState extends State<CharacterMemoryScreen> {
  final _scrollController = ScrollController();
  final _pendingChanges = <String, Future<void>>{};

  late final _cardId = widget.cardId ?? LunaRustBridge.activeCharacterCard.id;
  CharacterMemoryVaultDto? _vault;
  int _view = 0;
  bool _loadFailed = false;
  bool _refreshing = false;
  bool _recentExpanded = false;

  @override
  void initState() {
    super.initState();
    LunaRustBridge.activeCharacterMemory.addListener(_onActiveVaultChanged);
    unawaited(_loadVault());
  }

  @override
  void dispose() {
    LunaRustBridge.activeCharacterMemory.removeListener(_onActiveVaultChanged);
    _scrollController.dispose();
    dismissLunaToast();
    super.dispose();
  }

  void _onActiveVaultChanged() {
    final current = _vault;
    final incoming = LunaRustBridge.activeCharacterMemory.value;
    if (current == null ||
        incoming.cardId != _cardId ||
        _pendingChanges.containsKey(incoming.cardId) ||
        incoming.updatedAtMs.compareTo(current.updatedAtMs) <= 0) {
      return;
    }
    setState(() => _vault = incoming);
  }

  Future<void> _loadVault() async {
    final int view = ++_view;
    final cardId = _cardId;
    // Reopening a role during a write must read after that write completes.
    final pending = _pendingChanges[cardId];
    if (pending != null) await pending;
    if (!mounted || _view != view) return;
    try {
      final next = await LunaRustBridge.loadMemoryVault(cardId: cardId);
      if (!mounted || _view != view) return;
      if (next.cardId != cardId) {
        throw StateError('Memory vault belongs to a different role');
      }
      setState(() {
        _vault = next;
      });
    } catch (_) {
      if (mounted && _view == view) setState(() => _loadFailed = true);
    }
  }

  Future<void> _changeVault(
    String cardId,
    Future<CharacterMemoryVaultDto> Function() change, {
    required String failure,
    bool refresh = false,
  }) async {
    if (!mounted || _cardId != cardId || _pendingChanges.containsKey(cardId)) {
      return;
    }
    final int view = _view;
    final previous = _vault;
    final done = Completer<void>();
    setState(() {
      _pendingChanges[cardId] = done.future;
      _refreshing = refresh;
    });
    CharacterMemoryVaultDto? updated;
    try {
      final next = await change();
      if (next.cardId != cardId) {
        throw StateError('Memory vault belongs to a different role');
      }
      updated = next;
      if (refresh && next.summary.trim().isEmpty && mounted && _view == view) {
        final known = {
          for (final entry in previous?.entries ?? const <MemoryEntryDto>[])
            if (entry.active) entry.id,
        };
        if (!next.entries.any(
          (entry) => entry.active && !known.contains(entry.id),
        )) {
          showLunaToast(context, '暂无新记忆可整理');
        }
      }
    } catch (error) {
      if (mounted && _view == view) {
        final detail = refresh
            ? switch (error) {
                String message => message,
                StateError(:final message) => message,
                _ => failure,
              }
            : failure;
        showLunaToast(context, detail, isError: true);
        if (refresh) {
          // Observation may have committed notes before reflection failed.
          try {
            updated = await LunaRustBridge.loadMemoryVault(cardId: cardId);
          } catch (_) {
            // Keep the current vault and the original error shown above.
          }
        }
      }
    } finally {
      _pendingChanges.remove(cardId);
      done.complete();
      if (mounted && _view == view) {
        setState(() {
          _vault = updated ?? _vault;
          _refreshing = false;
        });
      }
    }
  }

  Future<_MemoryEdit?> _showEditor(BuildContext context, _MemoryEditor editor) {
    return showLunaGlassPopup<_MemoryEdit>(context, builder: (_) => editor);
  }

  Future<void> _editImpression(
    BuildContext context,
    CharacterMemoryVaultDto vault,
  ) async {
    final int view = _view;
    final draft = await _showEditor(
      context,
      _MemoryEditor(
        title: '编辑核心印象',
        content: vault.summary,
        impressionLimit: vault.impressionLimit,
      ),
    );
    if (draft == null || !mounted || _view != view) return;
    await _changeVault(
      vault.cardId,
      () => LunaRustBridge.saveMemorySummary(
        cardId: vault.cardId,
        summary: draft.content,
      ),
      failure: '无法保存核心印象',
    );
  }

  Future<void> _editEntry(
    BuildContext context,
    CharacterMemoryVaultDto vault, [
    MemoryEntryDto? entry,
  ]) async {
    final int view = _view;
    NoteDetailDto? detail;
    if (entry != null && LunaRustBridge.hasMemoryStorage) {
      try {
        detail = await memoryDetail(cardId: vault.cardId, entryId: entry.id);
      } catch (_) {
        if (context.mounted) showLunaToast(context, '无法读取记忆来源', isError: true);
        return;
      }
      if (!mounted || !context.mounted || _view != view) return;
    }
    final draft = await _showEditor(
      context,
      _MemoryEditor(
        detail: detail,
        title: entry == null
            ? '新增记忆'
            : entry.pendingReview
            ? '待确认的变更'
            : '编辑记忆',
        content: entry?.editableContent ?? '',
        pinned: entry?.pinned ?? false,
        canRemove: entry != null,
        review: entry?.pendingReview ?? false,
      ),
    );
    if (draft == null || !mounted || _view != view) return;
    if (draft.remove && entry != null) {
      if (!context.mounted) return;
      final confirmed = await showLunaDestructiveConfirmation(
        context,
        title: '删除这条记忆？',
        confirmLabel: '删除',
      );
      if (!confirmed || !mounted || _view != view) return;
      await _changeVault(
        vault.cardId,
        () => LunaRustBridge.removeMemoryEntry(
          cardId: vault.cardId,
          entryId: entry.id,
        ),
        failure: '无法删除记忆',
      );
      return;
    }
    if (entry != null &&
        detail != null &&
        draft.content == entry.editableContent) {
      if (detail.audience.any(
        (g) => g.allowed != draft.groups.contains(g.groupId),
      )) {
        try {
          await setMemoryAudience(
            cardId: vault.cardId,
            entryId: entry.id,
            projection: detail.projection!,
            groups: draft.groups,
          );
        } catch (_) {
          if (context.mounted) showLunaToast(context, '群聊授权未保存', isError: true);
          return;
        }
      }
      if (draft.pinned == entry.pinned) return;
    }
    await _changeVault(
      vault.cardId,
      () => LunaRustBridge.saveMemoryEntry(
        cardId: vault.cardId,
        entryId: entry?.id,
        content: draft.content,
        importance: entry?.importance ?? 4,
        pinned: draft.pinned,
      ),
      failure: '无法保存记忆',
    );
  }

  Future<void> _clearVault(CharacterMemoryVaultDto vault) async {
    final int view = _view;
    final String name =
        LunaRustBridge.characterCard(vault.cardId)?.name ?? vault.cardName;
    final confirmed = await showLunaDestructiveConfirmation(
      context,
      title: '清空「$name」的记忆？',
      confirmLabel: '清空',
    );
    if (!confirmed || !mounted || _view != view) return;
    await _changeVault(
      vault.cardId,
      () => LunaRustBridge.wipeCharacterMemory(cardId: vault.cardId),
      failure: '无法清空角色记忆',
    );
  }

  Future<void> _handleClearFromMenu(CharacterMemoryVaultDto vault) async {
    final int view = _view;
    if (mounted && _view == view) {
      await _clearVault(vault);
    }
  }

  Future<void> _removeBackground(
    CharacterMemoryVaultDto vault,
    RecentMemoryBackgroundDto background,
  ) async {
    final view = _view;
    final confirmed = await showLunaDestructiveConfirmation(
      context,
      title: '删除这段语境？',
      confirmLabel: '删除',
    );
    if (!confirmed || !mounted || _view != view) return;
    await _changeVault(
      vault.cardId,
      () => LunaRustBridge.removeRecentMemoryBackground(
        cardId: vault.cardId,
        background: background,
      ),
      failure: '无法删除这段语境',
    );
  }

  List<MemoryEntryDto> _visibleEntries(CharacterMemoryVaultDto? vault) {
    if (vault == null) return const [];
    return vault.entries.where((entry) => entry.active).toList()..sort((a, b) {
      final int byTime = b.createdAtMs.compareTo(a.createdAtMs);
      return byTime != 0 ? byTime : a.id.compareTo(b.id);
    });
  }

  Widget _buildImpression(
    BuildContext context,
    CharacterMemoryVaultDto? vault, {
    required bool busy,
    required bool canRefresh,
  }) {
    final String summary = vault?.summary.trim() ?? '';
    return LunaSurface(
      key: CharacterMemoryScreen.summaryCardKey,
      borderRadius: prism.AppCorner.xl,
      rimIntensity: 0.62,
      frostStrength: 0.40,
      rimAngleRad: -0.40,
      padding: const EdgeInsets.fromLTRB(18, 10, 10, 16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(child: Text('核心印象', style: _sectionStyle(context))),
              IconButton(
                key: CharacterMemoryScreen.editSummaryKey,
                tooltip: '编辑核心印象',
                onPressed: vault == null || busy
                    ? null
                    : () => _editImpression(context, vault),
                icon: LunaGlyph.newChat(size: 17, color: _muted(context)),
              ),
              IconButton(
                key: CharacterMemoryScreen.refreshSummaryKey,
                tooltip: '刷新核心印象',
                onPressed: vault == null || busy || !canRefresh
                    ? null
                    : () {
                        HapticFeedback.selectionClick();
                        unawaited(
                          _changeVault(
                            vault.cardId,
                            () => LunaRustBridge.regenerateMemorySummary(
                              cardId: vault.cardId,
                            ),
                            failure: '无法刷新核心印象',
                            refresh: true,
                          ),
                        );
                      },
                icon: _refreshing
                    ? SizedBox.square(
                        dimension: 17,
                        child: CircularProgressIndicator(
                          strokeWidth: 1.6,
                          color: LunaBackdropStyle.glassForegroundOf(context),
                          semanticsLabel: '正在整理核心印象',
                        ),
                      )
                    : LunaGlyph.refresh(size: 17, color: _muted(context)),
              ),
            ],
          ),
          if (_loadFailed) ...[
            Text('无法读取角色记忆', style: _memoryStyle(context)),
            TextButton(
              onPressed: () {
                setState(() => _loadFailed = false);
                unawaited(_loadVault());
              },
              style: TextButton.styleFrom(
                foregroundColor: LunaBackdropStyle.glassForegroundOf(context),
              ),
              child: const Text('重试'),
            ),
          ] else if (vault == null)
            Padding(
              padding: EdgeInsets.symmetric(vertical: 5),
              child: SizedBox.square(
                dimension: 18,
                child: CircularProgressIndicator(
                  semanticsLabel: '正在读取角色记忆',
                  color: _muted(context),
                  strokeWidth: 1.6,
                ),
              ),
            )
          else
            Padding(
              padding: const EdgeInsets.only(right: 8),
              child: summary.isEmpty
                  ? Text('暂无核心印象', style: TextStyle(color: _muted(context)))
                  : SelectableText(
                      summary,
                      contextMenuBuilder: buildLunaTextMenu,
                      style: _memoryStyle(context),
                    ),
            ),
          if (vault != null)
            Padding(
              padding: const EdgeInsets.only(top: 7),
              child: Text(
                _impressionCount(summary, vault.impressionLimit),
                style: TextStyle(color: _muted(context), fontSize: 12),
              ),
            ),
        ],
      ),
    );
  }

  Widget _buildEntry(
    BuildContext context,
    CharacterMemoryVaultDto vault,
    MemoryEntryDto entry,
    bool busy,
  ) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color ink = LunaBackdropStyle.glassForegroundOf(context);
    return prism.PressSurface(
      key: ValueKey(entry.id),
      fill: const Color(0x00000000),
      shape: prism.AppShape.all(prism.AppCorner.md),
      inkColor: ink,
      inert: busy,
      showsHover: !busy,
      onPressed: busy
          ? null
          : () {
              HapticFeedback.selectionClick();
              _editEntry(context, vault, entry);
            },
      child: Padding(
        padding: const EdgeInsets.fromLTRB(14, 8, 4, 8),
        child: Row(
          children: [
            Expanded(child: Text(entry.content, style: _memoryStyle(context))),
            if (entry.activation != MemoryActivation.active)
              IconButton(
                tooltip: entry.pendingReview
                    ? '确认变更'
                    : entry.activation == MemoryActivation.archived
                    ? '移出归档'
                    : '激活记忆',
                onPressed: busy
                    ? null
                    : () => _setArchived(vault, entry, false),
                icon: entry.pendingReview
                    ? LunaGlyph.check(size: 17, color: _muted(context))
                    : entry.activation == MemoryActivation.archived
                    ? LunaGlyph.unarchive(size: 17, color: _muted(context))
                    : LunaGlyph.pulseBolt(size: 17, color: _muted(context)),
              ),
            if (entry.activation != MemoryActivation.archived)
              IconButton(
                tooltip: '归档记忆',
                onPressed: busy ? null : () => _setArchived(vault, entry, true),
                icon: LunaGlyph.archive(size: 17, color: _muted(context)),
              ),
            if (!entry.pendingReview)
              IconButton(
                tooltip: entry.pinned ? '取消置顶' : '星标置顶',
                onPressed: busy
                    ? null
                    : () {
                        HapticFeedback.selectionClick();
                        unawaited(
                          _changeVault(
                            vault.cardId,
                            () => LunaRustBridge.toggleMemoryPin(
                              cardId: vault.cardId,
                              entryId: entry.id,
                            ),
                            failure: '无法更改星标',
                          ),
                        );
                      },
                icon: LunaGlyph.sparkleStar(
                  size: 17,
                  color: entry.pinned
                      ? (isStandard ? scheme.primary : ink)
                      : _muted(context),
                  filled: entry.pinned,
                ),
              ),
          ],
        ),
      ),
    );
  }

  void _setArchived(
    CharacterMemoryVaultDto vault,
    MemoryEntryDto entry,
    bool archived,
  ) async {
    if (!archived && LunaRustBridge.hasMemoryStorage) {
      try {
        final detail = await memoryDetail(
          cardId: vault.cardId,
          entryId: entry.id,
        );
        if (!mounted || _cardId != vault.cardId) return;
        if (entry.pendingReview && detail.previous == null) {
          showLunaToast(context, '原记忆已变更，请重新检查', isError: true);
          return;
        }
        if (detail.previous case final old?) {
          final ok = await showLunaDestructiveConfirmation(
            context,
            title: '替换原记忆？',
            message: '原来：$old\n现在：${entry.content}',
            confirmLabel: '确认替换',
          );
          if (!ok || !mounted) return;
        }
      } catch (_) {
        if (mounted) showLunaToast(context, '请刷新记忆后重试', isError: true);
        return;
      }
    }
    HapticFeedback.selectionClick();
    unawaited(
      _changeVault(
        vault.cardId,
        () => LunaRustBridge.setMemoryArchived(
          cardId: vault.cardId,
          entryId: entry.id,
          archived: archived,
        ),
        failure: archived ? '无法归档记忆' : '无法激活记忆',
      ),
    );
  }

  Widget _buildRecentHeader(BuildContext context) => LunaSurface(
    borderRadius: prism.AppCorner.xl,
    onTap: () => setState(() {
      _recentExpanded = !_recentExpanded;
    }),
    padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 14),
    child: Semantics(
      expanded: _recentExpanded,
      child: Row(
        children: [
          Expanded(child: Text('近期语境', style: _sectionStyle(context))),
          LunaGlyph.expand(expanded: _recentExpanded, color: _muted(context)),
        ],
      ),
    ),
  );

  Widget _buildBackground(
    BuildContext context,
    CharacterMemoryVaultDto vault,
    RecentMemoryBackgroundDto background,
    bool busy,
  ) => Padding(
    padding: const EdgeInsets.fromLTRB(12, 6, 0, 6),
    child: Row(
      children: [
        Expanded(
          child: SelectableText(
            background.text,
            style: _memoryStyle(context),
            contextMenuBuilder: buildLunaTextMenu,
          ),
        ),
        IconButton(
          tooltip: '删除这段语境',
          onPressed: busy ? null : () => _removeBackground(vault, background),
          icon: LunaGlyph.trash(size: 17, color: _muted(context)),
        ),
      ],
    ),
  );

  @override
  Widget build(BuildContext context) {
    final vault = _vault;
    final entries = _visibleEntries(vault);
    final groups = <_MemoryGroup, List<MemoryEntryDto>>{};
    for (final entry in entries) {
      (groups[_MemoryGroup.of(entry)] ??= []).add(entry);
    }
    final bool busy = _pendingChanges.containsKey(_cardId);
    final bool canClear =
        vault != null &&
        (vault.summary.trim().isNotEmpty ||
            vault.entries.isNotEmpty ||
            vault.recentBackground.isNotEmpty ||
            vault.totalTurnsIngested > 0);

    return LunaSettingsPage.slivers(
      screenKey: CharacterMemoryScreen.screenKey,
      controller: _scrollController,
      bottomPadding: 36,
      adaptiveGlass: true,
      buildSlivers: (context) => [
        SliverToBoxAdapter(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _buildImpression(
                context,
                vault,
                busy: busy,
                canRefresh:
                    entries.isNotEmpty || LunaRustBridge.hasMemoryStorage,
              ),
              if (vault != null) ...[
                const SizedBox(height: 14),
                _buildRecentHeader(context),
              ],
            ],
          ),
        ),
        if (vault != null)
          SliverToBoxAdapter(
            child: LunaGlassReveal(
              child: !_recentExpanded
                  ? null
                  : vault.recentBackground.isEmpty
                  ? Padding(
                      padding: EdgeInsets.fromLTRB(12, 12, 12, 0),
                      child: Text(
                        '暂无近期语境',
                        style: TextStyle(color: _muted(context)),
                      ),
                    )
                  : ConstrainedBox(
                      constraints: const BoxConstraints(maxHeight: 280),
                      child: ListView.separated(
                        primary: false,
                        padding: EdgeInsets.zero,
                        shrinkWrap: true,
                        itemCount: vault.recentBackground.length,
                        itemBuilder: (context, index) => _buildBackground(
                          context,
                          vault,
                          vault.recentBackground[index],
                          busy,
                        ),
                        separatorBuilder: (_, _) =>
                            const LunaGlassCardDivider(),
                      ),
                    ),
            ),
          ),
        if (vault != null) ...[
          SliverToBoxAdapter(
            child: Padding(
              padding: const EdgeInsets.fromLTRB(12, 22, 12, 4),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text('记忆流', style: _sectionStyle(context)),
                  if (entries.isEmpty)
                    Padding(
                      padding: EdgeInsets.only(top: 10),
                      child: Text(
                        '暂无记忆',
                        style: TextStyle(color: _muted(context)),
                      ),
                    ),
                ],
              ),
            ),
          ),
          for (final group in _MemoryGroup.values)
            if (groups[group] case final members?) ...[
              SliverToBoxAdapter(
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(12, 12, 12, 0),
                  child: Text(
                    group.label,
                    style: TextStyle(color: _muted(context), fontSize: 12),
                  ),
                ),
              ),
              SliverList.separated(
                itemCount: members.length,
                itemBuilder: (context, index) =>
                    _buildEntry(context, vault, members[index], busy),
                separatorBuilder: (_, _) => const LunaGlassCardDivider(),
              ),
            ],
        ],
      ],
      header: LunaGlassPageHeader(
        title: '记忆摘要',
        backButtonKey: CharacterMemoryScreen.backButtonKey,
        backRimAngleRad: -0.30,
        onBack: () => Navigator.of(context).maybePop(),
        trailingWidth: vault == null ? 46 : 99,
        trailing: vault == null
            ? null
            : Builder(
                builder: (context) => IgnorePointer(
                  ignoring: busy,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      LunaLiquidDropletButton<_Action>(
                        buttonKey: CharacterMemoryScreen.addButtonKey,
                        size: 46,
                        rotateIconOnOpen: true,
                        enabled: !busy,
                        semanticsLabel: '新增记忆',
                        iconBuilder: (_, color) =>
                            LunaGlyph.plus(size: 19, color: color),
                        actionsBuilder: (_) => [
                          LunaFluidMenuAction(
                            value: _Action.add,
                            label: '新增记忆',
                            icon: (color) => LunaGlyph.plus(color: color),
                          ),
                          LunaFluidMenuAction(
                            value: _Action.load,
                            label: '导入记忆',
                            icon: (color) => LunaGlyph.downArrow(color: color),
                          ),
                          LunaFluidMenuAction(
                            value: _Action.save,
                            label: '导出记忆',
                            icon: (color) => LunaGlyph.upArrow(color: color),
                          ),
                        ],
                        onSelected: (action) => action == _Action.add
                            ? _editEntry(context, vault)
                            : _transfer(action, vault),
                      ),
                      const SizedBox(width: 7),
                      LunaLiquidDropletButton<bool>(
                        buttonKey: CharacterMemoryScreen.moreMenuKey,
                        size: 46.0,
                        menuWidth: 184.0,
                        rimIntensity: 0.70,
                        rimAngleRad: 0.42,
                        enabled: !busy,
                        semanticsLabel: '更多记忆操作',
                        iconBuilder: (ctx, color) =>
                            LunaGlyph.more(color: busy ? _muted(ctx) : color),
                        actionsBuilder: (_) => <LunaFluidMenuAction<bool>>[
                          LunaFluidMenuAction<bool>(
                            value: false,
                            label: '撤销导入',
                            enabled: vault.entries.any(
                              (e) => e.id.startsWith('import:'),
                            ),
                            icon: (color) =>
                                LunaGlyph.refresh(color: color, size: 18),
                          ),
                          LunaFluidMenuAction<bool>(
                            itemKey: CharacterMemoryScreen.clearAllKey,
                            value: true,
                            label: '清空此角色记忆',
                            icon: (color) =>
                                LunaGlyph.trash(size: 17.5, color: color),
                            destructive: true,
                            enabled: canClear,
                          ),
                        ],
                        onSelected: (clear) {
                          if (clear) {
                            unawaited(_handleClearFromMenu(vault));
                          } else {
                            unawaited(_transfer(_Action.undo, vault));
                          }
                        },
                      ),
                    ],
                  ),
                ),
              ),
      ),
    );
  }
}

typedef _MemoryEdit = ({
  String content,
  bool pinned,
  bool remove,
  List<String> groups,
});

String _impressionCount(String text, int limit) =>
    '${text.trim().runes.length} / $limit 字';

class _MemoryEditor extends StatefulWidget {
  const _MemoryEditor({
    required this.title,
    required this.content,
    this.impressionLimit,
    this.pinned = false,
    this.canRemove = false,
    this.review = false,
    this.detail,
  });

  final String title;
  final String content;
  final int? impressionLimit;
  final bool pinned;
  final bool canRemove;
  final bool review;
  final NoteDetailDto? detail;

  @override
  State<_MemoryEditor> createState() => _MemoryEditorState();
}

class _MemoryEditorState extends State<_MemoryEditor> {
  late final _controller = TextEditingController(text: widget.content);
  late bool _pinned = widget.pinned;
  late final _groups = {
    for (final g in widget.detail?.audience ?? const <NoteAudienceDto>[])
      if (g.allowed) g.groupId,
  };
  bool _expanded = false;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _finish({bool remove = false}) {
    Navigator.of(context).pop<_MemoryEdit>((
      content: _controller.text.trim(),
      pinned: _pinned,
      remove: remove,
      groups: _groups.toList(),
    ));
  }

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color accent = isStandard
        ? scheme.primary
        : Theme.of(context).colorScheme.primary;
    final Color onAccent = isStandard
        ? scheme.onPrimary
        : LunaColors.onFill(accent);
    final Color fieldFill = isStandard
        ? (scheme.brightness == Brightness.dark
              ? scheme.surfaceContainerHighest
              : scheme.surfaceContainerHigh)
        : foreground.withAlpha(0x14);
    final OutlineInputBorder idleBorder = OutlineInputBorder(
      borderRadius: BorderRadius.circular(prism.AppCorner.lg),
      borderSide: isStandard
          ? BorderSide(
              color: scheme.outlineVariant.withValues(alpha: 0.45),
              width: 0.8,
            )
          : BorderSide.none,
    );
    final OutlineInputBorder focusedBorder = OutlineInputBorder(
      borderRadius: BorderRadius.circular(prism.AppCorner.lg),
      borderSide: BorderSide(color: accent, width: 1.4),
    );
    final Color cancelFill = isStandard
        ? (scheme.brightness == Brightness.dark
              ? scheme.surfaceContainerHighest
              : scheme.surfaceContainerHigh)
        : const Color(0x00000000);
    final Color dangerFill = isStandard
        ? scheme.errorContainer
        : const Color(0x00000000);
    final Color dangerInk = isStandard ? scheme.onErrorContainer : foreground;

    final Widget content = SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(20, 18, 20, 14),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(widget.title, style: _sectionStyle(context)),
          const SizedBox(height: 12),
          TextField(
            controller: _controller,
            contextMenuBuilder: buildLunaTextMenu,
            readOnly: widget.review,
            autofocus: !widget.review,
            cursorColor: accent,
            minLines: 2,
            maxLines: 5,
            style: _memoryStyle(context),
            decoration: InputDecoration(
              isDense: true,
              filled: true,
              fillColor: fieldFill,
              contentPadding: const EdgeInsets.all(12),
              border: idleBorder,
              enabledBorder: idleBorder,
              focusedBorder: focusedBorder,
            ),
          ),
          if (widget.impressionLimit case final limit?)
            Padding(
              padding: const EdgeInsets.only(top: 7),
              child: ValueListenableBuilder<TextEditingValue>(
                valueListenable: _controller,
                builder: (context, value, _) => Text(
                  _impressionCount(value.text, limit),
                  textAlign: TextAlign.end,
                  style: TextStyle(
                    color: value.text.trim().runes.length > limit
                        ? lunaSettingsErrorColor(context)
                        : _muted(context),
                    fontSize: 12,
                  ),
                ),
              ),
            )
          else if (!widget.review)
            Padding(
              padding: const EdgeInsets.only(top: 10),
              child: Align(
                alignment: Alignment.centerLeft,
                child: Semantics(
                  toggled: _pinned,
                  button: true,
                  child: prism.PressSurface(
                    fill: _pinned && isStandard
                        ? scheme.primaryContainer
                        : const Color(0x00000000),
                    shape: prism.AppShape.full,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 12,
                      vertical: 8,
                    ),
                    onPressed: () {
                      HapticFeedback.selectionClick();
                      setState(() => _pinned = !_pinned);
                    },
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        LunaGlyph.sparkleStar(
                          size: 16,
                          color: _pinned
                              ? (isStandard
                                    ? scheme.onPrimaryContainer
                                    : foreground)
                              : _muted(context),
                          filled: _pinned,
                        ),
                        const SizedBox(width: 6),
                        Text(
                          '星标置顶',
                          style: TextStyle(
                            color: _pinned
                                ? (isStandard
                                      ? scheme.onPrimaryContainer
                                      : foreground)
                                : foreground,
                            fontSize: 13.5,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          if (widget.detail case final detail?) ...[
            if (detail.previous case final old?)
              Text('原记忆：$old', style: _memoryStyle(context)),
            LunaSettingsRow(
              title: detail.source,
              icon: (c) => LunaGlyph.receipt(color: c),
              showChevron: detail.evidence != null,
              onTap: detail.evidence == null
                  ? null
                  : () => setState(() => _expanded = !_expanded),
            ),
            if (_expanded && detail.evidence != null)
              Text('「${detail.evidence}」', style: _memoryStyle(context)),
            if (_expanded &&
                detail.conversationId != null &&
                detail.messageId != null)
              LunaSettingsRow(
                title: '查看原消息',
                icon: (c) => LunaGlyph.bubble(color: c),
                onTap: () => showChatSource(
                  context,
                  detail.conversationId!,
                  detail.messageId!,
                  title: '记忆来源',
                ),
              ),
            if (detail.audience.isNotEmpty)
              ValueListenableBuilder(
                valueListenable: _controller,
                builder: (context, value, _) {
                  if (value.text.trim() != widget.content) {
                    return Text('编辑后将撤销群聊授权', style: _memoryStyle(context));
                  }
                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Text(
                        '可分享给群聊的摘要：${detail.projection}',
                        style: _memoryStyle(context),
                      ),
                      for (final g in detail.audience)
                        Row(
                          children: [
                            Expanded(
                              child: Text(g.name, style: _memoryStyle(context)),
                            ),
                            LunaGlassSwitch(
                              value: _groups.contains(g.groupId),
                              semanticsLabel: '允许分享到${g.name}',
                              onChanged: (v) => setState(() {
                                if (v) {
                                  _groups.add(g.groupId);
                                } else {
                                  _groups.remove(g.groupId);
                                }
                              }),
                            ),
                          ],
                        ),
                    ],
                  );
                },
              ),
          ],
          const SizedBox(height: 12),
          Wrap(
            alignment: WrapAlignment.end,
            spacing: 8,
            runSpacing: 6,
            children: [
              if (widget.canRemove)
                prism.PressSurface(
                  fill: dangerFill,
                  shape: prism.AppShape.full,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 16,
                    vertical: 10,
                  ),
                  onPressed: () {
                    HapticFeedback.selectionClick();
                    _finish(remove: true);
                  },
                  child: Text(
                    '删除',
                    style: TextStyle(
                      color: dangerInk,
                      fontSize: 14,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              prism.PressSurface(
                fill: cancelFill,
                shape: prism.AppShape.full,
                padding: const EdgeInsets.symmetric(
                  horizontal: 16,
                  vertical: 10,
                ),
                onPressed: () {
                  HapticFeedback.selectionClick();
                  Navigator.of(context).pop();
                },
                child: Text(
                  '取消',
                  style: TextStyle(
                    color: foreground,
                    fontSize: 14,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              if (!widget.review)
                ValueListenableBuilder<TextEditingValue>(
                  valueListenable: _controller,
                  builder: (context, value, _) {
                    final bool canSave = switch (widget.impressionLimit) {
                      final limit?
                          when value.text.trim().runes.length <= limit =>
                        true,
                      null
                          when value.text.trim().isNotEmpty &&
                              value.text.trim().runes.length <= 180 =>
                        true,
                      _ => false,
                    };
                    return prism.PressSurface(
                      fill: canSave
                          ? (isStandard ? accent : foreground.withAlpha(0x24))
                          : (isStandard
                                ? scheme.onSurface.withValues(alpha: 0.10)
                                : foreground.withAlpha(0x10)),
                      shape: prism.AppShape.full,
                      inert: !canSave,
                      showsHover: canSave,
                      padding: const EdgeInsets.symmetric(
                        horizontal: 18,
                        vertical: 10,
                      ),
                      onPressed: canSave
                          ? () {
                              HapticFeedback.selectionClick();
                              _finish();
                            }
                          : null,
                      child: Text(
                        '保存',
                        style: TextStyle(
                          color: canSave
                              ? (isStandard ? onAccent : foreground)
                              : _muted(context).withValues(alpha: 0.55),
                          fontSize: 14,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    );
                  },
                ),
            ],
          ),
        ],
      ),
    );

    return _memoryDialog(context, content);
  }
}

Widget _memoryDialog(BuildContext context, Widget content) {
  final isStandard =
      LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
  final scheme = prism.Theme.of(context).colorScheme;
  return Dialog(
    backgroundColor: Colors.transparent,
    insetPadding: const EdgeInsets.symmetric(horizontal: 18, vertical: 12),
    constraints: const BoxConstraints(maxWidth: 460),
    child: isStandard
        ? LunaSurface(
            level: prism.SurfaceLevel.floatingOf(scheme),
            borderRadius: prism.AppCorner.xxl,
            borderSide: LunaSurface.floatingBorderSideOf(
              context,
              alwaysOnPureBlack: true,
            ),
            shadows: LunaSurface.floatingShadowsOf(context, prominent: true),
            child: content,
          )
        : LiquidGlassCard(
            overlayStyle: LiquidGlassOverlayStyle.frosted,
            frostStrength: 0.44,
            rimIntensity: 0.62,
            child: content,
          ),
  );
}
