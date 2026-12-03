import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_text_menu.dart';

const _muted = Color(0x91FFFFFF);
const _sectionStyle = TextStyle(
  color: LunaColors.pureWhite,
  fontSize: 16,
  fontWeight: FontWeight.w600,
);
const _memoryStyle = TextStyle(
  color: LunaColors.primaryText,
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
  const CharacterMemoryScreen({super.key});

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

  String? _cardId;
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

  void _selectRole(String cardId) {
    if (cardId == (_cardId ?? LunaRustBridge.activeCharacterCard.id)) return;
    setState(() {
      _cardId = cardId;
      _vault = null;
      _refreshing = false;
      _loadFailed = false;
      _recentExpanded = false;
    });
    unawaited(_loadVault());
  }

  Future<void> _loadVault() async {
    final int view = ++_view;
    final String? cardId = _cardId;
    // Reopening a role during a write must read after that write completes.
    final pending = _pendingChanges[cardId];
    if (pending != null) await pending;
    if (!mounted || _view != view) return;
    try {
      final next = await LunaRustBridge.loadMemoryVault(cardId: cardId);
      if (!mounted || _view != view) return;
      if (cardId != null && next.cardId != cardId) {
        throw StateError('Memory vault belongs to a different role');
      }
      setState(() {
        _cardId = next.cardId;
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

  Future<_MemoryEdit?> _showEditor(_MemoryEditor editor) {
    return showDialog<_MemoryEdit>(
      context: context,
      barrierColor: const Color(0xBD000000),
      builder: (_) => editor,
    );
  }

  Future<void> _editImpression(CharacterMemoryVaultDto vault) async {
    final int view = _view;
    final draft = await _showEditor(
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
    CharacterMemoryVaultDto vault, [
    MemoryEntryDto? entry,
  ]) async {
    final int view = _view;
    final draft = await _showEditor(
      _MemoryEditor(
        title: entry == null ? '新增记忆' : '编辑记忆',
        content: entry?.content ?? '',
        pinned: entry?.pinned ?? false,
        canRemove: entry != null,
      ),
    );
    if (draft == null || !mounted || _view != view) return;
    if (draft.remove && entry != null) {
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

  Future<void> _openMoreMenu(
    BuildContext anchor,
    CharacterMemoryVaultDto vault,
    bool canClear,
  ) async {
    final view = _view;
    final overlay = Overlay.of(anchor, rootOverlay: true);
    final overlayBox = overlay.context.findRenderObject()! as RenderBox;
    final anchorBox = anchor.findRenderObject()! as RenderBox;
    final origin = anchorBox.localToGlobal(
      Offset(0, anchorBox.size.height + 6),
      ancestor: overlayBox,
    );
    final clear = await showMenu<bool>(
      context: anchor,
      useRootNavigator: true,
      position: RelativeRect.fromRect(
        origin & Size(anchorBox.size.width, 0),
        Offset.zero & overlayBox.size,
      ),
      elevation: 0,
      color: Colors.transparent,
      surfaceTintColor: Colors.transparent,
      menuPadding: EdgeInsets.zero,
      items: [
        PopupMenuItem<bool>(
          key: CharacterMemoryScreen.clearAllKey,
          value: true,
          enabled: canClear,
          padding: EdgeInsets.zero,
          child: LiquidGlassCard(
            borderRadius: 20,
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 14),
            child: Row(
              children: [
                const LunaGlyph.trash(size: 17, color: _muted),
                const SizedBox(width: 8),
                Flexible(
                  child: Text(
                    '清空此角色记忆',
                    style: canClear
                        ? _memoryStyle
                        : _memoryStyle.copyWith(color: _muted),
                  ),
                ),
              ],
            ),
          ),
        ),
      ],
    );
    if (clear == true && mounted && _view == view) await _clearVault(vault);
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
    CharacterMemoryVaultDto? vault, {
    required bool busy,
    required bool canRefresh,
  }) {
    final String summary = vault?.summary.trim() ?? '';
    return LiquidGlassCard(
      key: CharacterMemoryScreen.summaryCardKey,
      rimIntensity: 0.62,
      frostStrength: 0.40,
      rimAngleRad: -0.40,
      padding: const EdgeInsets.fromLTRB(18, 10, 10, 16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              const Expanded(child: Text('核心印象', style: _sectionStyle)),
              IconButton(
                key: CharacterMemoryScreen.editSummaryKey,
                tooltip: '编辑核心印象',
                onPressed: vault == null || busy
                    ? null
                    : () => _editImpression(vault),
                icon: const LunaGlyph.newChat(size: 17, color: _muted),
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
                    ? const SizedBox.square(
                        dimension: 17,
                        child: CircularProgressIndicator(
                          strokeWidth: 1.6,
                          color: LunaColors.pureWhite,
                          semanticsLabel: '正在整理核心印象',
                        ),
                      )
                    : const LunaGlyph.refresh(size: 17, color: _muted),
              ),
            ],
          ),
          if (_loadFailed) ...[
            const Text('无法读取角色记忆', style: _memoryStyle),
            TextButton(
              onPressed: () {
                setState(() => _loadFailed = false);
                unawaited(_loadVault());
              },
              style: TextButton.styleFrom(
                foregroundColor: LunaColors.pureWhite,
              ),
              child: const Text('重试'),
            ),
          ] else if (vault == null)
            const Padding(
              padding: EdgeInsets.symmetric(vertical: 5),
              child: SizedBox.square(
                dimension: 18,
                child: CircularProgressIndicator(
                  semanticsLabel: '正在读取角色记忆',
                  color: _muted,
                  strokeWidth: 1.6,
                ),
              ),
            )
          else
            Padding(
              padding: const EdgeInsets.only(right: 8),
              child: summary.isEmpty
                  ? const Text('暂无核心印象', style: TextStyle(color: _muted))
                  : SelectableText(
                      summary,
                      contextMenuBuilder: buildLunaTextMenu,
                      style: _memoryStyle,
                    ),
            ),
          if (vault != null)
            Padding(
              padding: const EdgeInsets.only(top: 7),
              child: Text(
                _impressionCount(summary, vault.impressionLimit),
                style: const TextStyle(color: _muted, fontSize: 12),
              ),
            ),
        ],
      ),
    );
  }

  Widget _buildEntry(
    CharacterMemoryVaultDto vault,
    MemoryEntryDto entry,
    bool busy,
  ) {
    return InkWell(
      key: ValueKey(entry.id),
      borderRadius: BorderRadius.circular(14),
      splashColor: const Color(0x15FFFFFF),
      onTap: busy ? null : () => _editEntry(vault, entry),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 6, 0, 6),
        child: Row(
          children: [
            Expanded(child: Text(entry.content, style: _memoryStyle)),
            if (entry.activation != MemoryActivation.active)
              IconButton(
                tooltip: '激活记忆',
                onPressed: busy
                    ? null
                    : () => _setArchived(vault, entry, false),
                icon: const LunaGlyph.pulseBolt(size: 17, color: _muted),
              ),
            if (entry.activation != MemoryActivation.archived)
              IconButton(
                tooltip: '归档记忆',
                onPressed: busy ? null : () => _setArchived(vault, entry, true),
                icon: const LunaGlyph.archive(size: 17, color: _muted),
              ),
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
                color: entry.pinned ? LunaColors.pureWhite : _muted,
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
  ) {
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

  Widget _buildRecentHeader() => LiquidGlassCard(
    interactive: true,
    onTap: () => setState(() => _recentExpanded = !_recentExpanded),
    padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 13),
    child: Semantics(
      expanded: _recentExpanded,
      child: Row(
        children: [
          const Expanded(child: Text('近期语境', style: _sectionStyle)),
          Icon(
            _recentExpanded ? Icons.expand_less : Icons.expand_more,
            color: _muted,
          ),
        ],
      ),
    ),
  );

  Widget _buildBackground(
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
            style: _memoryStyle,
            contextMenuBuilder: buildLunaTextMenu,
          ),
        ),
        IconButton(
          tooltip: '删除这段语境',
          onPressed: busy ? null : () => _removeBackground(vault, background),
          icon: const LunaGlyph.trash(size: 17, color: _muted),
        ),
      ],
    ),
  );

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safe = MediaQuery.paddingOf(context);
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

    return Scaffold(
      key: CharacterMemoryScreen.screenKey,
      backgroundColor: LunaColors.pureBlack,
      body: LunaPageBackdrop(
        isChat: false,
        child: Stack(
          children: [
            Positioned.fill(
              child: LiquidGlassTransformScope(
                repaint: _scrollController,
                child: CustomScrollView(
                  controller: _scrollController,
                  physics: const BouncingScrollPhysics(
                    parent: AlwaysScrollableScrollPhysics(),
                  ),
                  slivers: [
                    SliverPadding(
                      padding: EdgeInsets.fromLTRB(
                        16,
                        safe.top + 82,
                        16,
                        safe.bottom + 36,
                      ),
                      sliver: SliverMainAxisGroup(
                        slivers: [
                          SliverToBoxAdapter(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.stretch,
                              children: [
                                _MemoryRolePicker(
                                  selectedId: _cardId,
                                  onSelected: _selectRole,
                                ),
                                const SizedBox(height: 16),
                                _buildImpression(
                                  vault,
                                  busy: busy,
                                  canRefresh:
                                      entries.isNotEmpty ||
                                      LunaRustBridge.hasMemoryStorage,
                                ),
                                if (vault != null) ...[
                                  const SizedBox(height: 14),
                                  _buildRecentHeader(),
                                ],
                              ],
                            ),
                          ),
                          if (vault != null && _recentExpanded)
                            if (vault.recentBackground.isEmpty)
                              const SliverToBoxAdapter(
                                child: Padding(
                                  padding: EdgeInsets.fromLTRB(12, 12, 12, 0),
                                  child: Text(
                                    '暂无近期语境',
                                    style: TextStyle(color: _muted),
                                  ),
                                ),
                              )
                            else
                              SliverList.separated(
                                itemCount: vault.recentBackground.length,
                                itemBuilder: (_, index) => _buildBackground(
                                  vault,
                                  vault.recentBackground[index],
                                  busy,
                                ),
                                separatorBuilder: (_, _) =>
                                    const LunaGlassCardDivider(),
                              ),
                          if (vault != null) ...[
                            SliverToBoxAdapter(
                              child: Padding(
                                padding: const EdgeInsets.fromLTRB(
                                  12,
                                  22,
                                  12,
                                  4,
                                ),
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    const Text('记忆流', style: _sectionStyle),
                                    if (entries.isEmpty)
                                      const Padding(
                                        padding: EdgeInsets.only(top: 10),
                                        child: Text(
                                          '暂无记忆',
                                          style: TextStyle(color: _muted),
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
                                    padding: const EdgeInsets.fromLTRB(
                                      12,
                                      12,
                                      12,
                                      0,
                                    ),
                                    child: Text(
                                      group.label,
                                      style: const TextStyle(
                                        color: _muted,
                                        fontSize: 12,
                                      ),
                                    ),
                                  ),
                                ),
                                SliverList.separated(
                                  itemCount: members.length,
                                  itemBuilder: (_, index) =>
                                      _buildEntry(vault, members[index], busy),
                                  separatorBuilder: (_, _) =>
                                      const LunaGlassCardDivider(),
                                ),
                              ],
                          ],
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
            Positioned(
              left: 0,
              right: 0,
              top: 0,
              child: LunaGlassPageHeader(
                title: '记忆摘要',
                backButtonKey: CharacterMemoryScreen.backButtonKey,
                backRimAngleRad: -0.30,
                onBack: () => Navigator.of(context).maybePop(),
                trailing: vault == null
                    ? null
                    : IgnorePointer(
                        ignoring: busy,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            LiquidGlassCircleButton(
                              key: CharacterMemoryScreen.addButtonKey,
                              rimAngleRad: 0.52,
                              motion: LiquidButtonMotion.composeJelly,
                              semanticsLabel: '新增记忆',
                              onTap: () => _editEntry(vault),
                              child: LunaGlyph.plus(
                                size: 19,
                                color: busy ? _muted : LunaColors.pureWhite,
                              ),
                            ),
                            const SizedBox(width: 7),
                            Builder(
                              builder: (context) => LiquidGlassCircleButton(
                                key: CharacterMemoryScreen.moreMenuKey,
                                semanticsLabel: '更多记忆操作',
                                onTap: () =>
                                    _openMoreMenu(context, vault, canClear),
                                child: Icon(
                                  Icons.more_horiz,
                                  color: busy ? _muted : LunaColors.pureWhite,
                                  size: 21,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _MemoryRolePicker extends StatefulWidget {
  const _MemoryRolePicker({required this.selectedId, required this.onSelected});

  final String? selectedId;
  final ValueChanged<String> onSelected;

  @override
  State<_MemoryRolePicker> createState() => _MemoryRolePickerState();
}

class _MemoryRolePickerState extends State<_MemoryRolePicker> {
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final duration = MediaQuery.disableAnimationsOf(context)
        ? Duration.zero
        : const Duration(milliseconds: 190);
    return ValueListenableBuilder<PersonaLibraryDto>(
      valueListenable: LunaRustBridge.personaLibrary,
      builder: (context, library, _) {
        final active = LunaRustBridge.activeCharacterCard;
        final selected = widget.selectedId == null
            ? active
            : LunaRustBridge.characterCard(widget.selectedId!) ?? active;
        return LiquidGlassCard(
          rimAngleRad: 0.28,
          child: Material(
            color: Colors.transparent,
            child: Column(
              children: [
                InkWell(
                  key: LunaCurrentPersonaDropletBar.defaultBarKey,
                  borderRadius: BorderRadius.circular(26),
                  onTap: () {
                    HapticFeedback.selectionClick();
                    setState(() => _open = !_open);
                  },
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(minHeight: 56),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 18),
                      child: Row(
                        children: [
                          const LunaGlyph.sparkleStar(
                            size: 19,
                            color: LunaColors.pureWhite,
                            filled: true,
                          ),
                          const SizedBox(width: 12),
                          const Text('人设', style: _sectionStyle),
                          const SizedBox(width: 10),
                          Expanded(
                            child: Text(
                              selected.name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              textAlign: TextAlign.end,
                              style: _memoryStyle,
                            ),
                          ),
                          const SizedBox(width: 8),
                          AnimatedRotation(
                            duration: duration,
                            curve: Curves.easeOutCubic,
                            turns: _open ? .25 : 0,
                            child: const LunaGlyph.chevronRight(size: 15),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
                AnimatedSize(
                  duration: duration,
                  curve: Curves.easeOutCubic,
                  alignment: Alignment.topCenter,
                  onEnd: LiquidGlassFastMotion.notifyLayoutShift,
                  child: _open
                      ? ConstrainedBox(
                          key: LunaCurrentPersonaDropletBar.dropletListKey,
                          constraints: const BoxConstraints(maxHeight: 226),
                          child: ListView.builder(
                            padding: const EdgeInsets.fromLTRB(8, 0, 8, 8),
                            primary: false,
                            shrinkWrap: true,
                            itemCount: library.cards.length,
                            itemBuilder: (context, index) {
                              final card = library.cards[index];
                              return ListTile(
                                shape: RoundedRectangleBorder(
                                  borderRadius: BorderRadius.circular(16),
                                ),
                                title: Text(
                                  card.name,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: _memoryStyle,
                                ),
                                selected: selected.id == card.id,
                                selectedTileColor: const Color(0x0CFFFFFF),
                                trailing: selected.id == card.id
                                    ? const LunaGlyph.check(
                                        size: 16,
                                        color: LunaColors.pureWhite,
                                      )
                                    : null,
                                onTap: () {
                                  HapticFeedback.selectionClick();
                                  setState(() => _open = false);
                                  widget.onSelected(card.id);
                                },
                              );
                            },
                          ),
                        )
                      : const SizedBox(width: double.infinity),
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}

typedef _MemoryEdit = ({String content, bool pinned, bool remove});

String _impressionCount(String text, int limit) =>
    '${text.trim().runes.length} / $limit 字';

class _MemoryEditor extends StatefulWidget {
  const _MemoryEditor({
    required this.title,
    required this.content,
    this.impressionLimit,
    this.pinned = false,
    this.canRemove = false,
  });

  final String title;
  final String content;
  final int? impressionLimit;
  final bool pinned;
  final bool canRemove;

  @override
  State<_MemoryEditor> createState() => _MemoryEditorState();
}

class _MemoryEditorState extends State<_MemoryEditor> {
  late final _controller = TextEditingController(text: widget.content);
  late bool _pinned = widget.pinned;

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
    ));
  }

  @override
  Widget build(BuildContext context) {
    return Dialog(
      backgroundColor: Colors.transparent,
      insetPadding: const EdgeInsets.symmetric(horizontal: 18, vertical: 12),
      constraints: const BoxConstraints(maxWidth: 460),
      child: LiquidGlassCard(
        frostStrength: 0.44,
        rimIntensity: 0.62,
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(18, 17, 18, 12),
          child: TextButtonTheme(
            data: TextButtonThemeData(
              style: TextButton.styleFrom(
                foregroundColor: LunaColors.pureWhite,
                disabledForegroundColor: const Color(0x4DFFFFFF),
                minimumSize: const Size(52, 44),
                shape: const StadiumBorder(),
              ),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              mainAxisSize: MainAxisSize.min,
              children: [
                Text(widget.title, style: _sectionStyle),
                const SizedBox(height: 12),
                TextField(
                  controller: _controller,
                  contextMenuBuilder: buildLunaTextMenu,
                  autofocus: true,
                  cursorColor: LunaColors.pureWhite,
                  minLines: 2,
                  maxLines: 5,
                  style: _memoryStyle,
                  decoration: InputDecoration(
                    isDense: true,
                    filled: true,
                    fillColor: const Color(0x14FFFFFF),
                    contentPadding: const EdgeInsets.all(12),
                    border: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(16),
                      borderSide: BorderSide.none,
                    ),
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
                              ? const Color(0xFFFFA0A8)
                              : _muted,
                          fontSize: 12,
                        ),
                      ),
                    ),
                  )
                else
                  Align(
                    alignment: Alignment.centerLeft,
                    child: Semantics(
                      toggled: _pinned,
                      child: TextButton.icon(
                        onPressed: () {
                          HapticFeedback.selectionClick();
                          setState(() => _pinned = !_pinned);
                        },
                        icon: LunaGlyph.sparkleStar(
                          size: 16,
                          color: _pinned ? LunaColors.pureWhite : _muted,
                          filled: _pinned,
                        ),
                        label: const Text('星标置顶'),
                      ),
                    ),
                  ),
                const SizedBox(height: 8),
                Wrap(
                  alignment: WrapAlignment.end,
                  spacing: 6,
                  children: [
                    if (widget.canRemove)
                      TextButton(
                        onPressed: () => _finish(remove: true),
                        child: const Text('删除'),
                      ),
                    TextButton(
                      onPressed: () => Navigator.of(context).pop(),
                      child: const Text('取消'),
                    ),
                    ValueListenableBuilder<TextEditingValue>(
                      valueListenable: _controller,
                      builder: (context, value, _) => TextButton(
                        style: TextButton.styleFrom(
                          backgroundColor: const Color(0x24FFFFFF),
                        ),
                        onPressed: switch (widget.impressionLimit) {
                          final limit?
                              when value.text.trim().runes.length <= limit =>
                            _finish,
                          null when value.text.trim().isNotEmpty => _finish,
                          _ => null,
                        },
                        child: const Text('保存'),
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
