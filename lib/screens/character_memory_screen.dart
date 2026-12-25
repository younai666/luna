import 'dart:async';

import 'package:flutter/material.dart';

import 'package:luna/screens/memory/memory_conflict_banner.dart';
import 'package:luna/screens/memory/memory_entry_actions.dart';
import 'package:luna/screens/memory/memory_header_actions.dart';
import 'package:luna/screens/memory/memory_impression_card.dart';
import 'package:luna/screens/memory/memory_list_item.dart';
import 'package:luna/screens/memory/memory_style.dart';
import 'package:luna/screens/memory/memory_topic_section.dart';
import 'package:luna/screens/memory/memory_transfer_sheet.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/widgets/luna_cute_controls.dart';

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
  static const Key searchToggleKey = Key('luna_memory_search_toggle');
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
  final _searchController = TextEditingController();
  final _pendingChanges = <String, Future<void>>{};

  late final _cardId = widget.cardId ?? LunaRustBridge.activeCharacterCard.id;
  CharacterMemoryVaultDto? _vault;
  int _view = 0;
  bool _loadFailed = false;
  bool _refreshing = false;
  bool _recentExpanded = false;
  bool _searchOpen = false;
  String _searchQuery = '';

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
    _searchController.dispose();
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
        _loadFailed = false;
      });
    } catch (_) {
      if (mounted && _view == view) setState(() => _loadFailed = true);
    }
  }

  Future<bool> _changeVault(
    String cardId,
    Future<CharacterMemoryVaultDto> Function() change, {
    required String failure,
    bool refresh = false,
  }) async {
    if (!mounted || _cardId != cardId || _pendingChanges.containsKey(cardId)) {
      return false;
    }
    final int view = _view;
    final previous = _vault;
    final done = Completer<void>();
    setState(() {
      _pendingChanges[cardId] = done.future;
      _refreshing = refresh;
    });
    CharacterMemoryVaultDto? updated;
    bool succeeded = false;
    try {
      final next = await change();
      if (next.cardId != cardId) {
        throw StateError('Memory vault belongs to a different role');
      }
      updated = next;
      succeeded = true;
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
    return succeeded;
  }

  Future<void> _clearVault(CharacterMemoryVaultDto vault) =>
      performClearVault(
        context,
        vault: vault,
        apply: _changeVault,
        stillValid: _validator(),
      );

  Future<void> _removeBackground(
    CharacterMemoryVaultDto vault,
    RecentMemoryBackgroundDto background,
  ) => performRemoveBackground(
    context,
    vault: vault,
    background: background,
    apply: _changeVault,
    stillValid: _validator(),
  );

  bool Function() _validator() {
    final int view = _view;
    return () => mounted && _view == view;
  }

  List<MemoryEntryDto> _activeEntries(CharacterMemoryVaultDto? vault) {
    if (vault == null) return const [];
    return vault.entries.where((e) => e.active).toList()..sort((a, b) {
      final int byTime = b.createdAtMs.compareTo(a.createdAtMs);
      return byTime != 0 ? byTime : a.id.compareTo(b.id);
    });
  }

  List<MemoryEntryDto> _filteredStreamEntries(List<MemoryEntryDto> all) {
    final q = _searchQuery.trim().toLowerCase();
    return [
      for (final entry in all)
        if (!entry.pendingReview &&
            (q.isEmpty ||
                entry.content.toLowerCase().contains(q) ||
                (entry.sourceGroupName?.toLowerCase().contains(q) ?? false)))
          entry,
    ];
  }

  @override
  Widget build(BuildContext context) {
    final vault = _vault;
    final allActive = _activeEntries(vault);
    final pendingReviews = [
      for (final entry in allActive)
        if (entry.pendingReview) entry,
    ];
    final streamEntries = _filteredStreamEntries(allActive);
    final groups = <_MemoryGroup, List<MemoryEntryDto>>{};
    for (final entry in streamEntries) {
      (groups[_MemoryGroup.of(entry)] ??= []).add(entry);
    }
    final bool busy = _pendingChanges.containsKey(_cardId);
    final bool canClear =
        vault != null &&
        (vault.summary.trim().isNotEmpty ||
            vault.entries.isNotEmpty ||
            vault.recentBackground.isNotEmpty ||
            vault.dreamTopics.isNotEmpty ||
            vault.totalTurnsIngested > 0);
    final String title = vault == null ? '记忆摘要' : '${vault.cardName} · 记忆';
    final int view = _view;
    bool stillValid() => mounted && _view == view;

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
              MemoryImpressionCard(
                cardKey: CharacterMemoryScreen.summaryCardKey,
                editButtonKey: CharacterMemoryScreen.editSummaryKey,
                refreshButtonKey: CharacterMemoryScreen.refreshSummaryKey,
                vault: vault,
                loadFailed: _loadFailed,
                busy: busy,
                refreshing: _refreshing,
                canRefresh:
                    allActive.isNotEmpty || LunaRustBridge.hasMemoryStorage,
                onRetry: () {
                  setState(() => _loadFailed = false);
                  unawaited(_loadVault());
                },
                onEdit: () => performEditImpression(
                  context,
                  vault: vault!,
                  apply: _changeVault,
                  stillValid: stillValid,
                ),
                onRefresh: () => unawaited(
                  performMemoryRefresh(
                    context,
                    vault: vault!,
                    apply: _changeVault,
                  ),
                ),
              ),
              if (vault != null && pendingReviews.isNotEmpty) ...[
                const SizedBox(height: 12),
                MemoryConflictBanner(
                  cardId: vault.cardId,
                  entries: pendingReviews,
                  busy: busy,
                  onResolve: (entry, {required accept, editedContent}) =>
                      _changeVault(
                        vault.cardId,
                        () => LunaRustBridge.resolveMemoryPendingReview(
                          cardId: vault.cardId,
                          entryId: entry.id,
                          accept: accept,
                          editedContent: editedContent,
                        ),
                        failure: '无法处理待确认变更',
                      ),
                ),
              ],
              if (vault != null) ...[
                const SizedBox(height: 12),
                MemoryRecentSection(
                  expanded: _recentExpanded,
                  items: vault.recentBackground,
                  busy: busy,
                  onToggle: () =>
                      setState(() => _recentExpanded = !_recentExpanded),
                  onRemove: (bg) => unawaited(_removeBackground(vault, bg)),
                ),
              ],
            ],
          ),
        ),
        if (vault != null) ...[
          SliverToBoxAdapter(
            child: MemoryStreamHeader(
              searchToggleKey: CharacterMemoryScreen.searchToggleKey,
              showSearchBar: _searchOpen,
              isEmpty: streamEntries.isEmpty,
              filtering: _searchQuery.trim().isNotEmpty,
              controller: _searchController,
              onToggleSearch: () => setState(() {
                _searchOpen = !_searchOpen;
                if (!_searchOpen) {
                  _searchQuery = '';
                  _searchController.clear();
                }
              }),
              onQueryChanged: (q) => setState(() => _searchQuery = q),
            ),
          ),
          for (final group in _MemoryGroup.values)
            if (groups[group] case final members?) ...[
              SliverToBoxAdapter(
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(10, 12, 10, 6),
                  child: Text(
                    group.label,
                    style: TextStyle(
                      color: memoryCanvasMuted(context),
                      fontSize: 12,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ),
              ),
              SliverList.separated(
                itemCount: members.length,
                itemBuilder: (context, index) {
                  final entry = members[index];
                  return MemoryListItem(
                    entry: entry,
                    busy: busy,
                    onEdit: () => performEditEntry(
                      context,
                      vault: vault,
                      apply: _changeVault,
                      stillValid: stillValid,
                      entry: entry,
                    ),
                    onToggleArchive: (archived) => unawaited(
                      performSetArchived(
                        context,
                        vault: vault,
                        entry: entry,
                        archived: archived,
                        apply: _changeVault,
                        stillValid: stillValid,
                      ),
                    ),
                    onTogglePin: () => unawaited(
                      _changeVault(
                        vault.cardId,
                        () => LunaRustBridge.toggleMemoryPin(
                          cardId: vault.cardId,
                          entryId: entry.id,
                        ),
                        failure: '无法更改置顶',
                      ),
                    ),
                  );
                },
                separatorBuilder: (_, _) => const SizedBox(height: 8),
              ),
            ],
        ],
      ],
      header: LunaGlassPageHeader(
        title: title,
        backButtonKey: CharacterMemoryScreen.backButtonKey,
        backRimAngleRad: -0.30,
        onBack: () => Navigator.of(context).maybePop(),
        trailingWidth: vault == null ? 44 : 96,
        trailing: vault == null
            ? null
            : Builder(
                builder: (ctx) => MemoryHeaderActions(
                  addButtonKey: CharacterMemoryScreen.addButtonKey,
                  moreMenuKey: CharacterMemoryScreen.moreMenuKey,
                  clearAllKey: CharacterMemoryScreen.clearAllKey,
                  vault: vault,
                  busy: busy,
                  canClear: canClear,
                  onAddAction: (action) => action == MemoryAction.add
                      ? performEditEntry(
                          ctx,
                          vault: vault,
                          apply: _changeVault,
                          stillValid: stillValid,
                        )
                      : runMemoryTransfer(
                          ctx,
                          action: action,
                          vault: vault,
                          applyChange: (change, {required failure}) =>
                              _changeVault(
                                vault.cardId,
                                change,
                                failure: failure,
                              ),
                        ),
                  onUndoImport: () => unawaited(
                    runMemoryTransfer(
                      ctx,
                      action: MemoryAction.undo,
                      vault: vault,
                      applyChange: (change, {required failure}) =>
                          _changeVault(vault.cardId, change, failure: failure),
                    ),
                  ),
                  onClearAll: () => unawaited(_clearVault(vault)),
                ),
              ),
      ),
    );
  }
}
