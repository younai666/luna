import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_liquid_droplet_button.dart';
import 'package:luna/widgets/luna_text_menu.dart';

Color _muted(BuildContext context) =>
    LunaBackdropStyle.glassForegroundOf(context).withAlpha(0xA8);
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
    final draft = await _showEditor(
      context,
      _MemoryEditor(
        title: entry == null ? '新增记忆' : '编辑记忆',
        content: entry?.editableContent ?? '',
        pinned: entry?.pinned ?? false,
        canRemove: entry != null,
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
    return InkWell(
      key: ValueKey(entry.id),
      borderRadius: BorderRadius.circular(14),
      splashColor: LunaBackdropStyle.glassForegroundOf(context).withAlpha(0x15),
      onTap: busy ? null : () => _editEntry(context, vault, entry),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 6, 0, 6),
        child: Row(
          children: [
            Expanded(child: Text(entry.content, style: _memoryStyle(context))),
            if (entry.activation != MemoryActivation.active)
              IconButton(
                tooltip: '激活记忆',
                onPressed: busy
                    ? null
                    : () => _setArchived(vault, entry, false),
                icon: LunaGlyph.pulseBolt(size: 17, color: _muted(context)),
              ),
            if (entry.activation != MemoryActivation.archived)
              IconButton(
                tooltip: '归档记忆',
                onPressed: busy ? null : () => _setArchived(vault, entry, true),
                icon: LunaGlyph.archive(size: 17, color: _muted(context)),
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
                color: entry.pinned
                    ? LunaBackdropStyle.glassForegroundOf(context)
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

  Widget _buildRecentHeader(BuildContext context) => LiquidGlassCard(
    interactive: true,
    onTap: () => setState(() {
      _recentExpanded = !_recentExpanded;
    }),
    padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 13),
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
                      LiquidGlassCircleButton(
                        key: CharacterMemoryScreen.addButtonKey,
                        rimAngleRad: 0.52,
                        motion: LiquidButtonMotion.composeJelly,
                        semanticsLabel: '新增记忆',
                        onTap: () => _editEntry(context, vault),
                        child: LunaGlyph.plus(
                          size: 19,
                          color: busy
                              ? _muted(context)
                              : LunaBackdropStyle.glassForegroundOf(context),
                        ),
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
        overlayStyle: LiquidGlassOverlayStyle.frosted,
        frostStrength: 0.44,
        rimIntensity: 0.62,
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(18, 17, 18, 12),
          child: TextButtonTheme(
            data: TextButtonThemeData(
              style: TextButton.styleFrom(
                foregroundColor: LunaBackdropStyle.glassForegroundOf(context),
                disabledForegroundColor: LunaBackdropStyle.glassForegroundOf(
                  context,
                ).withAlpha(0x4D),
                minimumSize: const Size(52, 44),
                shape: const StadiumBorder(),
              ),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              mainAxisSize: MainAxisSize.min,
              children: [
                Text(widget.title, style: _sectionStyle(context)),
                const SizedBox(height: 12),
                TextField(
                  controller: _controller,
                  contextMenuBuilder: buildLunaTextMenu,
                  autofocus: true,
                  cursorColor: LunaBackdropStyle.glassForegroundOf(context),
                  minLines: 2,
                  maxLines: 5,
                  style: _memoryStyle(context),
                  decoration: InputDecoration(
                    isDense: true,
                    filled: true,
                    fillColor: LunaBackdropStyle.glassForegroundOf(context)
                        .withAlpha(0x14),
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
                              ? lunaSettingsErrorColor(context)
                              : _muted(context),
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
                          color: _pinned
                              ? LunaBackdropStyle.glassForegroundOf(context)
                              : _muted(context),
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
                          backgroundColor: LunaBackdropStyle.glassForegroundOf(
                            context,
                          ).withAlpha(0x24),
                        ),
                        onPressed: switch (widget.impressionLimit) {
                          final limit?
                              when value.text.trim().runes.length <= limit =>
                            _finish,
                          null
                              when value.text.trim().isNotEmpty &&
                                  value.text.trim().runes.length <= 180 =>
                            _finish,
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
