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

class CharacterMemoryScreen extends StatefulWidget {
  const CharacterMemoryScreen({super.key});

  static const Key screenKey = Key('luna_character_memory_screen');
  static const Key backButtonKey = Key('luna_memory_back');
  static const Key addButtonKey = Key('luna_memory_add');
  static const Key refreshSummaryKey = Key('luna_memory_refresh_summary');
  static const Key editSummaryKey = Key('luna_memory_edit_summary');
  static const Key summaryCardKey = Key('luna_memory_summary_card');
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
    } catch (_) {
      if (mounted && _view == view) {
        showLunaToast(context, failure, isError: true);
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
      _MemoryEditor(title: '编辑核心印象', content: vault.summary, isSummary: true),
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

  List<MemoryEntryDto> _visibleEntries(CharacterMemoryVaultDto? vault) {
    if (vault == null) return const [];
    return vault.entries.where((entry) => entry.active).toList()..sort((a, b) {
      if (a.pinned != b.pinned) return a.pinned ? -1 : 1;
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
                icon: const LunaNewChatGlyph(size: 17, color: _muted),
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
                    : const LunaRefreshGlyph(size: 17, color: _muted),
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
              icon: LunaSparkleStarGlyph(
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

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safe = MediaQuery.paddingOf(context);
    final vault = _vault;
    final entries = _visibleEntries(vault);
    final bool busy = _pendingChanges.containsKey(_cardId);
    final bool canClear =
        vault != null &&
        (vault.summary.trim().isNotEmpty ||
            vault.entries.isNotEmpty ||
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
                                  canRefresh: entries.isNotEmpty,
                                ),
                                if (vault != null)
                                  Padding(
                                    padding: const EdgeInsets.fromLTRB(
                                      12,
                                      22,
                                      12,
                                      7,
                                    ),
                                    child: Column(
                                      crossAxisAlignment:
                                          CrossAxisAlignment.start,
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
                              ],
                            ),
                          ),
                          if (vault != null && entries.isNotEmpty)
                            SliverList.separated(
                              itemCount: entries.length,
                              itemBuilder: (_, index) =>
                                  _buildEntry(vault, entries[index], busy),
                              separatorBuilder: (_, _) =>
                                  const LunaGlassCardDivider(),
                            ),
                          if (canClear)
                            SliverToBoxAdapter(
                              child: Padding(
                                padding: const EdgeInsets.only(top: 18),
                                child: LiquidGlassCard(
                                  key: CharacterMemoryScreen.clearAllKey,
                                  borderRadius: 24,
                                  rimIntensity: 0.54,
                                  frostStrength: 0.36,
                                  interactive: !busy,
                                  onTap: busy ? null : () => _clearVault(vault),
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 14,
                                    vertical: 14,
                                  ),
                                  child: const Row(
                                    mainAxisAlignment: MainAxisAlignment.center,
                                    children: [
                                      LunaTrashGlyph(size: 17, color: _muted),
                                      SizedBox(width: 8),
                                      Flexible(
                                        child: Text(
                                          '清空此角色记忆',
                                          style: _memoryStyle,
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
                        child: LiquidGlassCircleButton(
                          key: CharacterMemoryScreen.addButtonKey,
                          rimAngleRad: 0.52,
                          motion: LiquidButtonMotion.composeJelly,
                          semanticsLabel: '新增记忆',
                          onTap: () => _editEntry(vault),
                          child: LunaPlusGlyph(
                            size: 19,
                            color: busy ? _muted : LunaColors.pureWhite,
                          ),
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
                          const LunaSparkleStarGlyph(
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
                            child: const LunaChevronRightGlyph(size: 15),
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
                                    ? const LunaCheckGlyph(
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

class _MemoryEditor extends StatefulWidget {
  const _MemoryEditor({
    required this.title,
    required this.content,
    this.isSummary = false,
    this.pinned = false,
    this.canRemove = false,
  });

  final String title;
  final String content;
  final bool isSummary;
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
                if (!widget.isSummary)
                  Align(
                    alignment: Alignment.centerLeft,
                    child: Semantics(
                      toggled: _pinned,
                      child: TextButton.icon(
                        onPressed: () {
                          HapticFeedback.selectionClick();
                          setState(() => _pinned = !_pinned);
                        },
                        icon: LunaSparkleStarGlyph(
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
                        onPressed:
                            widget.isSummary || value.text.trim().isNotEmpty
                            ? _finish
                            : null,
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
