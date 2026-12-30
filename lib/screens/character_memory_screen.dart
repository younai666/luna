import 'dart:async';
import 'dart:math' as math;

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
  static const Key loadMoreKey = Key('luna_memory_load_more');
  static const int pageSize = 50;

  @override
  State<CharacterMemoryScreen> createState() => _CharacterMemoryScreenState();
}

class _CharacterMemoryScreenState extends State<CharacterMemoryScreen> {
  final _scrollController = ScrollController();
  final _searchController = TextEditingController();
  final _pendingChanges = <String, Future<void>>{};

  late final _cardId = widget.cardId ?? LunaRustBridge.activeCharacterCard.id;
  CharacterMemoryVaultDto? _vault;
  List<MemoryEntryDto> _pendingReviews = const [];
  List<MemoryEntryDto> _entries = const [];
  int _totalEntries = 0;
  int _totalAllEntries = 0;
  int _nextOffset = 0;
  bool _hasMore = false;
  bool _loadingMore = false;
  int _view = 0;
  bool _loadFailed = false;
  bool _refreshing = false;
  bool _recentExpanded = false;
  bool _searchOpen = false;
  String _searchQuery = '';

  @override
  void initState() {
    super.initState();
    _scrollController.addListener(_onScroll);
    LunaRustBridge.activeCharacterMemory.addListener(_onActiveVaultChanged);
    unawaited(_loadVault());
  }

  @override
  void dispose() {
    _scrollController.removeListener(_onScroll);
    LunaRustBridge.activeCharacterMemory.removeListener(_onActiveVaultChanged);
    _scrollController.dispose();
    _searchController.dispose();
    dismissLunaToast();
    super.dispose();
  }

  void _onScroll() {
    if (!_hasMore ||
        _loadingMore ||
        _pendingChanges.containsKey(_cardId) ||
        !_scrollController.hasClients) {
      return;
    }
    if (_scrollController.position.extentAfter < 240) {
      unawaited(_loadMore());
    }
  }

  CharacterMemoryVaultDto _vaultFromPage(
    CharacterMemoryPageDto page,
    List<MemoryEntryDto> pendingReviews,
    List<MemoryEntryDto> entries,
  ) => CharacterMemoryVaultDto(
    cardId: page.cardId,
    cardName: page.cardName,
    summary: page.summary,
    impressionLimit: page.impressionLimit,
    entries: [...pendingReviews, ...entries],
    recentBackground: page.recentBackground,
    updatedAtMs: page.updatedAtMs,
    totalTurnsIngested: page.totalTurnsIngested,
    manualImpression: page.manualImpression,
    impressionSources: page.impressionSources,
    dreamTopics: page.dreamTopics,
    lastDreamAtMs: page.lastDreamAtMs,
  );

  void _applyPage(CharacterMemoryPageDto page) {
    _pendingReviews = page.pendingReviews;
    _entries = page.entries;
    _totalEntries = page.totalEntries;
    _totalAllEntries = page.totalAllEntries;
    _nextOffset = page.nextOffset;
    _hasMore = page.hasMore;
    _loadingMore = false;
    _vault = _vaultFromPage(page, _pendingReviews, _entries);
    _loadFailed = false;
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
    final active = incoming.entries.where((e) => e.active).toList()
      ..sort((a, b) {
        if (a.pinned != b.pinned) return a.pinned ? -1 : 1;
        final int byTime = b.createdAtMs.compareTo(a.createdAtMs);
        return byTime != 0 ? byTime : a.id.compareTo(b.id);
      });
    final pending = [for (final e in active) if (e.pendingReview) e];
    final q = _searchQuery.trim().toLowerCase();
    final filtered = [
      for (final e in active)
        if (!e.pendingReview &&
            (q.isEmpty ||
                e.content.toLowerCase().contains(q) ||
                (e.sourceGroupName?.toLowerCase().contains(q) ?? false)))
          e,
    ];
    setState(() {
      _vault = incoming;
      _pendingReviews = pending;
      if (!_hasMore || incoming.entries.length <= math.max(_entries.length, CharacterMemoryScreen.pageSize)) {
        _entries = filtered;
        _totalEntries = filtered.length;
        _totalAllEntries = incoming.entries.length;
        _nextOffset = filtered.length;
        _hasMore = false;
      }
    });
  }

  Future<void> _loadVault({int? windowLimit}) async {
    final int view = ++_view;
    final cardId = _cardId;
    final query = _searchQuery;
    final limit = (windowLimit ?? CharacterMemoryScreen.pageSize).clamp(
      CharacterMemoryScreen.pageSize,
      200,
    );
    final pending = _pendingChanges[cardId];
    if (pending != null) await pending;
    if (!mounted || _view != view) return;
    try {
      final page = await LunaRustBridge.loadMemoryVaultPage(
        cardId: cardId,
        query: query,
        offset: 0,
        limit: limit,
      );
      if (!mounted || _view != view) return;
      if (page.cardId != cardId) {
        throw StateError('Memory vault belongs to a different role');
      }
      setState(() => _applyPage(page));
    } catch (_) {
      if (mounted && _view == view) setState(() => _loadFailed = true);
    }
  }

  Future<void> _loadMore() async {
    if (!_hasMore || _loadingMore || _pendingChanges.containsKey(_cardId)) {
      return;
    }
    final int view = _view;
    final cardId = _cardId;
    final query = _searchQuery;
    final offset = _nextOffset;
    setState(() => _loadingMore = true);
    try {
      final page = await LunaRustBridge.loadMemoryVaultPage(
        cardId: cardId,
        query: query,
        offset: offset,
        limit: CharacterMemoryScreen.pageSize,
      );
      if (!mounted || _view != view) return;
      if (page.cardId != cardId) {
        throw StateError('Memory vault belongs to a different role');
      }
      setState(() {
        final seen = {for (final e in _entries) e.id};
        final merged = [
          ..._entries,
          for (final e in page.entries)
            if (seen.add(e.id)) e,
        ];
        _pendingReviews = page.pendingReviews;
        _entries = merged;
        _totalEntries = page.totalEntries;
        _totalAllEntries = page.totalAllEntries;
        _nextOffset = page.nextOffset;
        _hasMore = page.hasMore;
        _loadingMore = false;
        _vault = _vaultFromPage(page, _pendingReviews, _entries);
      });
    } catch (_) {
      if (mounted && _view == view) {
        setState(() => _loadingMore = false);
        showLunaToast(context, '无法加载更多记忆', isError: true);
      }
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
    final previousIds = {
      for (final entry in _entries)
        if (entry.active) entry.id,
      for (final entry in _pendingReviews)
        if (entry.active) entry.id,
    };
    final int reloadLimit = math.max(
      _entries.length,
      CharacterMemoryScreen.pageSize,
    );
    final done = Completer<void>();
    setState(() {
      _pendingChanges[cardId] = done.future;
      _refreshing = refresh;
    });
    CharacterMemoryPageDto? reloadedPage;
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
        if (!next.entries.any(
          (entry) => entry.active && !previousIds.contains(entry.id),
        )) {
          showLunaToast(context, '暂无新记忆可整理');
        }
      }
      try {
        final page = await LunaRustBridge.loadMemoryVaultPage(
          cardId: cardId,
          query: _searchQuery,
          offset: 0,
          limit: reloadLimit.clamp(CharacterMemoryScreen.pageSize, 200),
        );
        if (page.cardId == cardId) reloadedPage = page;
      } catch (_) {
        // Keep the mutated vault snapshot if re-paging fails.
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
            final page = await LunaRustBridge.loadMemoryVaultPage(
              cardId: cardId,
              query: _searchQuery,
              offset: 0,
              limit: reloadLimit.clamp(CharacterMemoryScreen.pageSize, 200),
            );
            if (page.cardId == cardId) reloadedPage = page;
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
          if (reloadedPage != null) {
            _applyPage(reloadedPage);
          } else if (updated != null) {
            final active = updated.entries.where((e) => e.active).toList()
              ..sort((a, b) {
                if (a.pinned != b.pinned) return a.pinned ? -1 : 1;
                final int byTime = b.createdAtMs.compareTo(a.createdAtMs);
                return byTime != 0 ? byTime : a.id.compareTo(b.id);
              });
            _pendingReviews = [
              for (final entry in active)
                if (entry.pendingReview) entry,
            ];
            final q = _searchQuery.trim().toLowerCase();
            _entries = [
              for (final entry in active)
                if (!entry.pendingReview &&
                    (q.isEmpty ||
                        entry.content.toLowerCase().contains(q) ||
                        (entry.sourceGroupName?.toLowerCase().contains(q) ??
                            false)))
                  entry,
            ];
            _totalEntries = _entries.length;
            _totalAllEntries = updated.entries.length;
            _nextOffset = _entries.length;
            _hasMore = false;
            _vault = updated;
          }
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

  @override
  Widget build(BuildContext context) {
    final vault = _vault;
    final pendingReviews = _pendingReviews;
    final streamEntries = _entries;
    final groups = <_MemoryGroup, List<MemoryEntryDto>>{};
    for (final entry in streamEntries) {
      (groups[_MemoryGroup.of(entry)] ??= []).add(entry);
    }
    final bool busy = _pendingChanges.containsKey(_cardId);
    final bool canClear =
        vault != null &&
        (vault.summary.trim().isNotEmpty ||
            _totalAllEntries > 0 ||
            vault.entries.isNotEmpty ||
            vault.recentBackground.isNotEmpty ||
            vault.dreamTopics.isNotEmpty ||
            vault.totalTurnsIngested > 0);
    final String title = vault == null ? '记忆摘要' : '${vault.cardName} · 记忆';
    final int view = _view;
    final int remaining = math.max(0, _totalEntries - streamEntries.length);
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
                    streamEntries.isNotEmpty ||
                    pendingReviews.isNotEmpty ||
                    LunaRustBridge.hasMemoryStorage,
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
              onToggleSearch: () {
                setState(() {
                  _searchOpen = !_searchOpen;
                  if (!_searchOpen) {
                    _searchQuery = '';
                    _searchController.clear();
                  }
                });
                if (!_searchOpen) unawaited(_loadVault());
              },
              onQueryChanged: (q) {
                setState(() => _searchQuery = q);
                unawaited(_loadVault());
              },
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
          if (_hasMore)
            SliverToBoxAdapter(
              child: Padding(
                padding: const EdgeInsets.only(top: 12),
                child: Center(
                  child: memoryActionButton(
                    context,
                    _loadingMore
                        ? '正在加载…'
                        : '加载更多（还有 $remaining 条）',
                    _loadingMore || busy ? null : () => unawaited(_loadMore()),
                    key: CharacterMemoryScreen.loadMoreKey,
                  ),
                ),
              ),
            ),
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
