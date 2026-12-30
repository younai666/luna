import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:luna/screens/character_memory_screen.dart';
import 'package:luna/screens/memory/dm_chat_search_screen.dart';
import 'package:luna/screens/memory/group_memory_screen.dart';
import 'package:luna/screens/memory/memory_conflict_banner.dart';
import 'package:luna/screens/memory/memory_list_item.dart';
import 'package:luna/screens/role_settings_screen.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_prism_localizations.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_glass_switch.dart';

CharacterCardDto _role(String id, String name) => CharacterCardDto(
  id: id,
  name: name,
  remarkName: '',
  description: '',
  characterSetting: '',
  relationshipBaseline: '',
  openingStatement: '',
  chatStyle: '',
  advancedPrompt: '',
  marks: '',
  avatarPath: '',
  isDefault: false,
  scene: '',
);

class _MemoryApi extends RustLibApi {
  _MemoryApi(this.vault);

  CharacterMemoryVaultDto vault;
  final removedBackgrounds = <(String, String, String)>[];
  final refreshes = <(String, int?)>[];
  final refreshOverwrites = <bool>[];
  final resolvedReviews = <(String, bool, String?)>[];
  final deletedLore = <String>[];
  final deletedRelations = <(String, String)>[];
  final revokedNotes = <(String, String, List<String>)>[];
  final dmSearches = <(String, String?)>[];
  GroupMemoryVaultDto? groupVault;
  MemoryVaultCountDto? summaryCount;
  Object? refreshError;
  Object? resolveReviewError;
  VoidCallback? beforeRefresh;
  int _request = 0;

  void _update({
    List<MemoryEntryDto>? entries,
    List<RecentMemoryBackgroundDto>? background,
    String? summary,
    bool? manualImpression,
    List<PortraitSourceDto>? impressionSources,
    List<DreamTopicDto>? dreamTopics,
  }) {
    vault = CharacterMemoryVaultDto(
      cardId: vault.cardId,
      cardName: vault.cardName,
      summary: summary ?? vault.summary,
      impressionLimit: vault.impressionLimit,
      entries: entries ?? vault.entries,
      recentBackground: background ?? vault.recentBackground,
      updatedAtMs: vault.updatedAtMs + 1,
      totalTurnsIngested: vault.totalTurnsIngested,
      manualImpression: manualImpression ?? vault.manualImpression,
      impressionSources: impressionSources ?? vault.impressionSources,
      dreamTopics: dreamTopics ?? vault.dreamTopics,
      lastDreamAtMs: vault.lastDreamAtMs,
    );
  }

  @override
  Future<NoteDetailDto> crateApiCharacterMemoryMemoryDetail({
    required String cardId,
    required String entryId,
  }) async {
    final match = vault.entries.where((e) => e.id == entryId).firstOrNull;
    if (match?.pendingReview == true) {
      return NoteDetailDto(
        source: '私聊 · 2026-12-12',
        evidence: '其实我搬家啦',
        previous: match?.previousContent,
        audience: const [],
      );
    }
    return const NoteDetailDto(
      source: '私聊 · 2026-12-12',
      evidence: '只和你说过',
      projection: '公开摘要',
      audience: [
        NoteAudienceDto(groupId: 'g1', name: '周末群', allowed: true),
        NoteAudienceDto(groupId: 'g2', name: '读书群', allowed: false),
      ],
    );
  }

  @override
  Future<void> crateApiCharacterMemorySetMemoryAudience({
    required String cardId,
    required String entryId,
    required String projection,
    required List<String> groups,
  }) async {
    revokedNotes.add((cardId, entryId, groups));
    if (vault.cardId == cardId) {
      _update(
        entries: [
          for (final e in vault.entries)
            if (e.id != entryId)
              e
            else
              MemoryEntryDto(
                id: e.id,
                content: e.content,
                editableContent: e.editableContent,
                importance: e.importance,
                pinned: e.pinned,
                active: e.active,
                activation: e.activation,
                pendingReview: e.pendingReview,
                createdAtMs: e.createdAtMs,
                updatedAtMs: e.updatedAtMs,
                sourceScope: e.sourceScope,
                sourceGroupName: e.sourceGroupName,
                origin: e.origin,
                evidenceCount: e.evidenceCount,
                evidenceOn: e.evidenceOn,
                sharedGroupCount: groups.length,
                previousContent: e.previousContent,
              ),
        ],
      );
    }
    final gv = groupVault;
    if (gv != null) {
      groupVault = GroupMemoryVaultDto(
        groupId: gv.groupId,
        lore: gv.lore,
        relations: gv.relations,
        sharedNotes: [
          for (final n in gv.sharedNotes)
            if (n.noteId != entryId || groups.contains(gv.groupId)) n,
        ],
      );
    }
  }

  @override
  Future<MemoryVaultCountDto>
  crateApiCharacterMemoryCountCharacterMemorySummary({
    required String cardId,
    required String today,
  }) async =>
      summaryCount ??
      MemoryVaultCountDto(
        visibleCount: vault.entries.where((e) => e.active).length,
        pendingReviewCount: vault.entries
            .where((e) => e.active && e.pendingReview)
            .length,
      );

  @override
  Future<CharacterMemoryVaultDto> crateApiCharacterMemoryResolvePendingReview({
    required String cardId,
    required String entryId,
    required bool accept,
    String? editedContent,
    required String today,
  }) async {
    if (resolveReviewError case final error?) throw error;
    resolvedReviews.add((entryId, accept, editedContent));
    _update(
      entries: [
        for (final e in vault.entries)
          if (e.id != entryId)
            e
          else if (accept)
            MemoryEntryDto(
              id: e.id,
              content: editedContent ?? e.content,
              editableContent: editedContent ?? e.editableContent,
              importance: e.importance,
              pinned: e.pinned,
              active: true,
              activation: MemoryActivation.active,
              pendingReview: false,
              createdAtMs: e.createdAtMs,
              updatedAtMs: e.updatedAtMs + 1,
              sourceScope: e.sourceScope,
              sourceGroupName: e.sourceGroupName,
              origin: e.origin,
              evidenceCount: e.evidenceCount,
              evidenceOn: e.evidenceOn,
              sharedGroupCount: e.sharedGroupCount,
              previousContent: e.previousContent,
            ),
      ],
    );
    return vault;
  }

  @override
  Future<GroupMemoryVaultDto> crateApiCharacterMemoryLoadGroupMemory({
    required String groupId,
  }) async =>
      groupVault ??
      GroupMemoryVaultDto(
        groupId: groupId,
        lore: const [],
        relations: const [],
        sharedNotes: const [],
      );

  @override
  Future<GroupMemoryPageDto> crateApiCharacterMemoryLoadGroupMemoryPage({
    required String groupId,
    required int loreOffset,
    required int loreLimit,
    required int relationsOffset,
    required int relationsLimit,
    required int sharedOffset,
    required int sharedLimit,
  }) async {
    final gv =
        groupVault ??
        GroupMemoryVaultDto(
          groupId: groupId,
          lore: const [],
          relations: const [],
          sharedNotes: const [],
        );
    final lore = loreLimit == 0
        ? const <GroupLoreDto>[]
        : gv.lore.skip(loreOffset).take(loreLimit).toList();
    final relations = relationsLimit == 0
        ? const <GroupRelationDto>[]
        : gv.relations.skip(relationsOffset).take(relationsLimit).toList();
    final shared = sharedLimit == 0
        ? const <GroupSharedNoteDto>[]
        : gv.sharedNotes.skip(sharedOffset).take(sharedLimit).toList();
    return GroupMemoryPageDto(
      groupId: gv.groupId,
      lore: lore,
      loreTotal: gv.lore.length,
      loreHasMore: loreOffset + lore.length < gv.lore.length,
      relations: relations,
      relationsTotal: gv.relations.length,
      relationsHasMore: relationsOffset + relations.length < gv.relations.length,
      sharedNotes: shared,
      sharedNotesTotal: gv.sharedNotes.length,
      sharedNotesHasMore: sharedOffset + shared.length < gv.sharedNotes.length,
    );
  }

  @override
  Future<void> crateApiCharacterMemoryDeleteGroupLore({
    required String groupId,
    required String loreId,
  }) async {
    deletedLore.add(loreId);
    final gv = groupVault;
    if (gv != null) {
      groupVault = GroupMemoryVaultDto(
        groupId: gv.groupId,
        lore: [for (final l in gv.lore) if (l.loreId != loreId) l],
        relations: gv.relations,
        sharedNotes: gv.sharedNotes,
      );
    }
  }

  @override
  Future<void> crateApiCharacterMemoryDeleteGroupRelation({
    required String groupId,
    required String fromCardId,
    required String toCardId,
  }) async {
    deletedRelations.add((fromCardId, toCardId));
    final gv = groupVault;
    if (gv != null) {
      groupVault = GroupMemoryVaultDto(
        groupId: gv.groupId,
        lore: gv.lore,
        relations: [
          for (final r in gv.relations)
            if (r.fromCardId != fromCardId || r.toCardId != toCardId) r,
        ],
        sharedNotes: gv.sharedNotes,
      );
    }
  }

  @override
  Future<List<PrivateChatSearchHitDto>>
  crateApiCharacterMemorySearchPrivateChatMessages({
    required String conversationId,
    required String cardId,
    required String query,
    String? speakerFilter,
    required int limit,
  }) async {
    dmSearches.add((query, speakerFilter));
    final all = [
      const PrivateChatSearchHitDto(
        conversationId: 'conv_dm',
        messageId: 'm1',
        position: 1,
        isUser: true,
        content: '我周末想去海边吹风',
        sentAtMs: 1000,
        localDate: '2026-12-10',
      ),
      const PrivateChatSearchHitDto(
        conversationId: 'conv_dm',
        messageId: 'm2',
        position: 2,
        isUser: false,
        content: '海边不错，记得带件外套',
        sentAtMs: 2000,
        localDate: '2026-12-10',
      ),
    ];
    return [
      for (final hit in all)
        if (hit.content.contains(query) &&
            (speakerFilter == null ||
                (speakerFilter == 'user' && hit.isUser) ||
                (speakerFilter == 'assistant' && !hit.isUser)))
          hit,
    ];
  }

  @override
  Future<CharacterMemoryVaultDto> crateApiCharacterMemoryLoadCharacterMemory({
    required String cardId,
    required String today,
  }) async => vault;

  @override
  Future<CharacterMemoryPageDto>
  crateApiCharacterMemoryLoadCharacterMemoryPage({
    required String cardId,
    required String today,
    String? query,
    required int offset,
    required int limit,
  }) async {
    final active = vault.entries.where((e) => e.active).toList()
      ..sort((a, b) {
        if (a.pinned != b.pinned) return a.pinned ? -1 : 1;
        final byTime = b.createdAtMs.compareTo(a.createdAtMs);
        return byTime != 0 ? byTime : a.id.compareTo(b.id);
      });
    final pendingReviews = [
      for (final e in active)
        if (e.pendingReview) e,
    ];
    final q = query?.trim().toLowerCase() ?? '';
    final filtered = [
      for (final e in active)
        if (!e.pendingReview &&
            (q.isEmpty ||
                e.content.toLowerCase().contains(q) ||
                (e.sourceGroupName?.toLowerCase().contains(q) ?? false)))
          e,
    ];
    final safeLimit = limit.clamp(1, 200);
    final slice = filtered.skip(offset).take(safeLimit).toList();
    final nextOffset = offset + slice.length;
    return CharacterMemoryPageDto(
      cardId: vault.cardId,
      cardName: vault.cardName,
      summary: vault.summary,
      impressionLimit: vault.impressionLimit,
      pendingReviews: pendingReviews,
      entries: slice,
      recentBackground: vault.recentBackground,
      updatedAtMs: vault.updatedAtMs,
      totalTurnsIngested: vault.totalTurnsIngested,
      manualImpression: vault.manualImpression,
      impressionSources: vault.impressionSources,
      dreamTopics: vault.dreamTopics,
      lastDreamAtMs: vault.lastDreamAtMs,
      totalEntries: filtered.length,
      totalAllEntries: vault.entries.length,
      hasMore: nextOffset < filtered.length,
      nextOffset: nextOffset,
    );
  }

  @override
  int crateApiLunaCoreStartLunaRequest() => ++_request;

  @override
  void crateApiLunaCoreCancelLunaRequest({required int id}) {}

  @override
  Future<CharacterMemoryVaultDto>
  crateApiCharacterMemoryRefreshCharacterMemorySummary({
    required String cardId,
    required String today,
    int? requestId,
    required bool overwriteManualImpression,
  }) {
    refreshes.add((cardId, requestId));
    refreshOverwrites.add(overwriteManualImpression);
    beforeRefresh?.call();
    if (refreshError case final error?) return Future.error(error);
    return Future.value(vault);
  }

  @override
  Future<CharacterMemoryVaultDto>
  crateApiCharacterMemorySetMemoryEntryArchived({
    required String cardId,
    required String entryId,
    required bool archived,
    required String today,
  }) async {
    expect(cardId, vault.cardId);
    _update(
      entries: [
        for (final entry in vault.entries)
          if (entry.id != entryId)
            entry
          else
            MemoryEntryDto(
              pendingReview: false,
              id: entry.id,
              content: entry.content,
              editableContent: entry.editableContent,
              importance: entry.importance,
              pinned: entry.pinned && !archived,
              active: entry.active,
              activation: archived
                  ? MemoryActivation.archived
                  : MemoryActivation.active,
              createdAtMs: entry.createdAtMs,
              updatedAtMs: entry.updatedAtMs + 1,
              sourceScope: entry.sourceScope,
              sourceGroupName: entry.sourceGroupName,
              origin: entry.origin,
              evidenceCount: entry.evidenceCount,
              evidenceOn: entry.evidenceOn,
              sharedGroupCount: entry.sharedGroupCount,
              previousContent: entry.previousContent,
            ),
      ],
    );
    return vault;
  }

  @override
  Future<CharacterMemoryVaultDto>
  crateApiCharacterMemoryDeleteRecentMemoryBackground({
    required String cardId,
    required String conversationId,
    required String backgroundId,
    required String today,
  }) async {
    removedBackgrounds.add((cardId, conversationId, backgroundId));
    _update(
      background: [
        for (final paragraph in vault.recentBackground)
          if (paragraph.conversationId != conversationId ||
              paragraph.id != backgroundId)
            paragraph,
      ],
    );
    return vault;
  }

  final previews = <bool>[];
  final imported = <String>[];
  @override
  Future<MemoryPreview> crateApiCharacterMemoryPreviewMemories({
    required String cardId,
    required String source,
    required bool smart,
  }) async {
    previews.add(smart);
    return MemoryPreview(
      entries: [
        for (final line in source.split('\n'))
          PortableMemory(
            content: line,
            topic: '',
            archived: false,
            importance: 3,
            phase: '',
            conflict: line == '新住址' ? '旧住址' : null,
          ),
      ],
      skipped: 0,
    );
  }

  @override
  Future<int> crateApiCharacterMemoryImportMemories({
    required String cardId,
    required String today,
    required List<PortableMemory> entries,
  }) async {
    expect(cardId, vault.cardId);
    imported.addAll(entries.map((e) => e.content));
    return entries.length;
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  test(
    'memory jobs report the stage without logging provider content',
    () async {
      addTearDown(LunaDiagnostics.clear);
      for (final (stage, cause, expected) in [
        (LunaEvent.memoryObserveFailed, '整理模型返回的格式无效（private）', '模型响应格式无效'),
        (LunaEvent.groupMemoryObserveFailed, '记忆模型请求失败：private', '模型请求失败'),
        (LunaEvent.memoryReflectFailed, '本地记忆读写失败：private', '本地记忆读写失败'),
        (LunaEvent.memoryObserveFailed, 'private', null),
      ]) {
        runLunaDetached(Future<void>.error(cause), stage);
        await Future<void>.delayed(Duration.zero);
        final entry = LunaDiagnostics.entries.value.first;
        expect(entry.event, stage);
        expect(entry.detail, expected);
      }
    },
  );

  test('memory history diagnostics keep the Rust bridge error text', () {
    addTearDown(LunaDiagnostics.clear);
    const cause = 'UNIQUE constraint failed: chat_messages.message_id';

    LunaDiagnostics.recordMemoryHistoryFailure(cause);

    final entry = LunaDiagnostics.entries.value.first;
    expect(entry.event, LunaEvent.memoryFailed);
    expect(entry.detail, cause);
  });

  testWidgets('refresh on an empty vault shows a quiet no-new-memory toast', (
    tester,
  ) async {
    final role = _role('mem_screen_empty_refresh', '纸灯');
    await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
    final api = _MemoryApi(
      CharacterMemoryVaultDto(
        cardId: role.id,
        cardName: role.name,
        summary: '',
        impressionLimit: 560,
        entries: const [],
        recentBackground: const [],
        updatedAtMs: 0,
        totalTurnsIngested: 0,
        manualImpression: false,
        impressionSources: const [],
        dreamTopics: const [],
        lastDreamAtMs: 0,
      ),
    );
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
    await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
    await tester.pumpAndSettle();
    expect(find.text('暂无记忆'), findsOneWidget);

    await tester.tap(find.byKey(CharacterMemoryScreen.refreshSummaryKey));
    await tester.pumpAndSettle();

    expect(find.text('暂无新记忆可整理'), findsOneWidget);
    expect(find.text('暂无记忆'), findsOneWidget);
    expect(api.refreshes, [(role.id, 1)]);
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pumpAndSettle();
  });

  testWidgets(
    'refresh bootstraps an empty vault and surfaces each stage error',
    (tester) async {
      final role = _role('mem_screen_refresh', '薄荷');
      await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
      final api = _MemoryApi(
        CharacterMemoryVaultDto(
          cardId: role.id,
          cardName: role.name,
          summary: '',
          impressionLimit: 560,
          entries: const [],
          recentBackground: const [],
          updatedAtMs: 0,
          totalTurnsIngested: 0,
          manualImpression: false,
          impressionSources: const [],
          dreamTopics: const [],
          lastDreamAtMs: 0,
        ),
      );
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      final indexing = Completer<void>();
      final syncs = <String>[];
      final oldSync = LunaRustBridge.syncHistoryBeforeMemoryRefresh;
      LunaRustBridge.syncHistoryBeforeMemoryRefresh = (cardId) {
        syncs.add(cardId);
        return indexing.future;
      };
      addTearDown(
        () => LunaRustBridge.syncHistoryBeforeMemoryRefresh = oldSync,
      );
      await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
      await tester.pumpAndSettle();

      final refresh = find.byKey(CharacterMemoryScreen.refreshSummaryKey);
      expect(tester.widget<IconButton>(refresh).onPressed, isNotNull);
      api.refreshError = '提取新记忆失败：整理模型返回的格式无效';
      await tester.tap(refresh);
      await tester.pump();
      expect(syncs, [role.id]);
      expect(api.refreshes, isEmpty);
      indexing.complete();
      await tester.pumpAndSettle();
      expect(api.refreshes, [(role.id, 1)]);
      expect(find.text('提取新记忆失败：整理模型返回的格式无效'), findsOneWidget);

      api.refreshError = '更新核心印象失败：核心印象未能提炼为独立背景';
      api.beforeRefresh = () => api._update(
        entries: const [
          MemoryEntryDto(
            pendingReview: false,
            id: 'tea-note',
            content: '用户爱喝焙茶。',
            editableContent: '用户爱喝焙茶。',
            importance: 3,
            pinned: false,
            active: true,
            activation: MemoryActivation.active,
            createdAtMs: 1,
            updatedAtMs: 1,
            sourceScope: 'dm',
            origin: 0,
            evidenceCount: 1,
            evidenceOn: '2026-12-12',
            sharedGroupCount: 0,
          ),
        ],
      );
      await tester.tap(refresh);
      await tester.pumpAndSettle();
      expect(find.text('更新核心印象失败：核心印象未能提炼为独立背景'), findsOneWidget);
      expect(find.text('用户爱喝焙茶。'), findsOneWidget);

      api.refreshError = null;
      api.beforeRefresh = () => api._update(summary: '喝焙茶是用户习惯的日常放松方式。');
      await tester.tap(refresh);
      await tester.pumpAndSettle();
      expect(api.refreshes, [(role.id, 1), (role.id, 2), (role.id, 3)]);
      expect(find.text('喝焙茶是用户习惯的日常放松方式。'), findsOneWidget);
      await tester.pumpWidget(const SizedBox.shrink());
      await tester.pumpAndSettle();
    },
  );

  testWidgets('memory view isolates roles and lists each active note once', (
    tester,
  ) async {
    final first = _role('mem_screen_first', '星河');
    final second = _role('mem_screen_second', '山茶');
    await LunaRustBridge.saveCharacterCardEntry(first, setActive: true);
    await LunaRustBridge.saveCharacterCardEntry(second, setActive: false);
    await LunaRustBridge.saveMemoryEntry(
      cardId: first.id,
      content: '每年秋天去海边',
      importance: 4,
      pinned: true,
    );
    await LunaRustBridge.saveMemoryEntry(
      cardId: first.id,
      content: '早餐常喝热牛奶',
      importance: 3,
      pinned: false,
    );
    final firstVault = await LunaRustBridge.saveMemorySummary(
      cardId: first.id,
      summary: '规律生活，偏爱近海旅行。',
    );
    await LunaRustBridge.saveMemoryEntry(
      cardId: second.id,
      content: '周末练习烘焙',
      importance: 3,
      pinned: false,
    );
    await LunaRustBridge.saveMemorySummary(
      cardId: second.id,
      summary: '喜欢在家做点心。',
    );

    await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
    await tester.pumpAndSettle();
    expect(find.text('核心印象'), findsOneWidget);
    expect(find.text('记忆流'), findsOneWidget);
    for (final label in ['画像', '事实', '关系', '约定']) {
      expect(find.text(label), findsNothing);
    }
    final pinned = find.text('每年秋天去海边');
    final ordinary = find.text('早餐常喝热牛奶');
    expect(pinned, findsOneWidget);
    expect(
      tester.getTopLeft(pinned).dy,
      lessThan(tester.getTopLeft(ordinary).dy),
    );

    final newerVault = CharacterMemoryVaultDto(
      cardId: first.id,
      cardName: first.name,
      summary: '更新后的星河印象。',
      impressionLimit: firstVault.impressionLimit,
      entries: [
        ...firstVault.entries,
        const MemoryEntryDto(
          pendingReview: false,
          id: 'superseded_note',
          content: '已失效的笔记',
          editableContent: '已失效的笔记',
          createdAtMs: 1,
          updatedAtMs: 1,
          importance: 3,
          pinned: false,
          active: false,
          activation: MemoryActivation.active,
          sourceScope: 'dm',
          origin: 0,
          evidenceCount: 1,
          evidenceOn: '2026-12-12',
          sharedGroupCount: 0,
        ),
      ],
      recentBackground: firstVault.recentBackground,
      updatedAtMs: firstVault.updatedAtMs + 1,
      totalTurnsIngested: firstVault.totalTurnsIngested,
      manualImpression: false,
      impressionSources: const [],
      dreamTopics: const [],
      lastDreamAtMs: 0,
    );
    LunaRustBridge.activeCharacterMemory.value = newerVault;
    await tester.pump();
    expect(find.text('更新后的星河印象。'), findsOneWidget);
    expect(find.text('已失效的笔记'), findsNothing);

    await tester.pumpWidget(
      MaterialApp(
        home: CharacterMemoryScreen(
          key: ValueKey(second.id),
          cardId: second.id,
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(LunaRustBridge.activeCharacterCard.id, first.id);
    expect(find.text('周末练习烘焙'), findsOneWidget);
    expect(pinned, findsNothing);

    // Simulate updates from the active chat while another role is visible.
    LunaRustBridge.activeCharacterMemory.value = firstVault;
    LunaRustBridge.activeCharacterMemory.value = newerVault;
    await tester.pump();
    expect(find.text('更新后的星河印象。'), findsNothing);
    expect(find.text('周末练习烘焙'), findsOneWidget);

    expect(find.byKey(CharacterMemoryScreen.clearAllKey), findsNothing);
    await tester.tap(find.byKey(CharacterMemoryScreen.moreMenuKey));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(CharacterMemoryScreen.clearAllKey));
    await tester.pumpAndSettle();
    expect(find.text('清空「山茶」的记忆？'), findsOneWidget);
    await tester.tap(find.text('清空'));
    await tester.pumpAndSettle();
    expect(find.text('暂无记忆'), findsOneWidget);
    await tester.pumpWidget(
      MaterialApp(
        home: CharacterMemoryScreen(key: ValueKey(first.id), cardId: first.id),
      ),
    );
    await tester.pumpAndSettle();
    expect(pinned, findsOneWidget);
  });

  testWidgets(
    'core impression stays editable and counts Unicode code points at the limit',
    (tester) async {
      final role = _role('mem_screen_impression', '流萤');
      await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
      await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
      await tester.pumpAndSettle();
      expect(find.text('0 / 560 字'), findsOneWidget);
      await tester.tap(find.byKey(CharacterMemoryScreen.editSummaryKey));
      await tester.pumpAndSettle();

      final field = find.byType(TextField);
      final save = find.widgetWithText(prism.PressSurface, '保存');
      final exact = '${List.filled(556, '月').join()}。末尾🪐';
      await tester.enterText(field, '$exact🪐');
      await tester.pump();
      expect(find.text('561 / 560 字'), findsOneWidget);
      expect(tester.widget<prism.PressSurface>(save).onPressed, isNull);
      await tester.enterText(field, exact);
      await tester.pump();
      expect(find.text('560 / 560 字'), findsOneWidget);
      expect(tester.widget<prism.PressSurface>(save).onPressed, isNotNull);
      await tester.tap(save);
      await tester.pumpAndSettle();
      final vault = await LunaRustBridge.loadMemoryVault(cardId: role.id);
      expect(vault.summary, exact);
      expect(find.text('560 / 560 字'), findsOneWidget);
    },
  );

  testWidgets(
    'faded entries can archive or activate and background deletes one paragraph',
    (tester) async {
      final role = _role('mem_screen_states', '残月');
      await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
      final api = _MemoryApi(
        CharacterMemoryVaultDto(
          cardId: role.id,
          cardName: role.name,
          summary: '',
          impressionLimit: 560,
          entries: const [
            MemoryEntryDto(
              pendingReview: false,
              id: 'faded-note',
              content: '她在学竹编。',
              editableContent: '她在学竹编。',
              importance: 3,
              pinned: false,
              active: true,
              activation: MemoryActivation.faded,
              createdAtMs: 1,
              updatedAtMs: 1,
              sourceScope: 'dm',
              origin: 0,
              evidenceCount: 1,
              evidenceOn: '2026-12-12',
              sharedGroupCount: 0,
            ),
          ],
          recentBackground: const [
            RecentMemoryBackgroundDto(
              conversationId: 'chat-1',
              id: 'part-1',
              text: '第一段语境。',
            ),
            RecentMemoryBackgroundDto(
              conversationId: 'chat-1',
              id: 'part-2',
              text: '第二段语境。',
            ),
          ],
          updatedAtMs: 2,
          totalTurnsIngested: 4,
          manualImpression: false,
          impressionSources: const [],
          dreamTopics: const [],
          lastDreamAtMs: 0,
        ),
      );
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
      await tester.pumpAndSettle();
      expect(find.text('已淡化'), findsOneWidget);
      expect(find.byTooltip('激活记忆'), findsOneWidget);
      await tester.tap(find.byTooltip('归档记忆'));
      await tester.pumpAndSettle();
      expect(find.text('已归档'), findsOneWidget);
      expect(find.text('已淡化'), findsNothing);
      await tester.tap(find.byTooltip('移出归档'));
      await tester.pumpAndSettle();
      expect(find.text('活跃'), findsOneWidget);
      expect(find.text('已归档'), findsNothing);

      final recent = find.text('近期语境');
      expect(find.text('第一段语境。'), findsNothing);
      await tester.tap(recent);
      await tester.pumpAndSettle();
      expect(find.text('第二段语境。'), findsOneWidget);
      await tester.tap(find.byTooltip('删除这段语境').first);
      await tester.pumpAndSettle();
      expect(find.text('删除这段语境？'), findsOneWidget);
      await tester.tap(find.text('删除'));
      await tester.pumpAndSettle();
      expect(api.removedBackgrounds, [(role.id, 'chat-1', 'part-1')]);
      expect(find.text('第一段语境。'), findsNothing);
      expect(find.text('第二段语境。'), findsOneWidget);
      await tester.tap(recent);
      await tester.pumpAndSettle();
      expect(find.text('第二段语境。'), findsNothing);
    },
  );

  testWidgets(
    'shared memory edits the raw sentence inside the 180 character limit',
    (tester) async {
      final role = _role('long_shared_edit', '月亮');
      await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
      final raw = '月' * 179;
      final display = '用户说「$raw」，角色回应「我记得」';
      final api = _MemoryApi(
        CharacterMemoryVaultDto(
          cardId: role.id,
          cardName: role.name,
          summary: '',
          impressionLimit: 560,
          entries: [
            MemoryEntryDto(
              pendingReview: false,
              id: 'shared',
              editableContent: raw,
              content: display,
              importance: 4,
              pinned: false,
              active: true,
              activation: MemoryActivation.active,
              createdAtMs: 1,
              updatedAtMs: 1,
              sourceScope: 'dm',
              origin: 0,
              evidenceCount: 1,
              evidenceOn: '2026-12-12',
              sharedGroupCount: 0,
            ),
          ],
          recentBackground: [],
          updatedAtMs: 1,
          totalTurnsIngested: 1,
          manualImpression: false,
          impressionSources: const [],
          dreamTopics: const [],
          lastDreamAtMs: 0,
        ),
      );
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
      await tester.pumpAndSettle();
      await tester.tap(find.text(display));
      await tester.pumpAndSettle();
      final field = find.byType(TextField);
      expect(tester.widget<TextField>(field).controller!.text, raw);
      expect(find.text('「只和你说过」'), findsNothing);
      await tester.tap(find.text('私聊 · 2026-12-12'));
      await tester.pumpAndSettle();
      expect(find.text('「只和你说过」'), findsOneWidget);
      final save = find.widgetWithText(prism.PressSurface, '保存');
      await tester.enterText(field, '$raw月月');
      await tester.pump();
      expect(tester.widget<prism.PressSurface>(save).onPressed, isNull);
      await tester.enterText(field, '$raw星');
      await tester.pump();
      expect(tester.widget<prism.PressSurface>(save).onPressed, isNotNull);
    },
  );

  testWidgets(
    'memory preview is local, leaves conflicts out and commits only on confirmation',
    (tester) async {
      final role = _role('transfer_dark', '林舟');
      await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
      final api = _MemoryApi(
        CharacterMemoryVaultDto(
          cardId: role.id,
          cardName: role.name,
          summary: '',
          impressionLimit: 560,
          entries: const [],
          recentBackground: const [],
          updatedAtMs: 0,
          totalTurnsIngested: 0,
          manualImpression: false,
          impressionSources: const [],
          dreamTopics: const [],
          lastDreamAtMs: 0,
        ),
      );
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      tester.view.devicePixelRatio = 1;
      tester.view.physicalSize = const Size(340, 560);
      addTearDown(tester.view.resetDevicePixelRatio);
      addTearDown(tester.view.resetPhysicalSize);
      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData.dark(),
          home: const CharacterMemoryScreen(),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(CharacterMemoryScreen.addButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.text('导入记忆'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), '爱吃糖\n新住址');
      await tester.tap(find.text('智能整理'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('取消'));
      await tester.pumpAndSettle();
      expect(api.previews, isEmpty);
      await tester.tap(find.text('预览'));
      await tester.pumpAndSettle();
      expect(api.previews, [false]);
      expect(find.text('已选 1 / 2 条'), findsOneWidget);
      expect(api.imported, isEmpty);
      await tester.tap(find.text('爱吃糖'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), '喜欢海盐糖');
      await tester.tap(find.text('保存'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('确认导入'));
      await tester.pumpAndSettle();
      expect(api.imported, ['喜欢海盐糖']);
      await tester.pumpWidget(const SizedBox.shrink());
      await tester.pumpAndSettle();
    },
  );

  testWidgets('editor scrolls to save with the keyboard open', (tester) async {
    final role = _role('mem_screen_editor', '纸月');
    await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(360, 560);
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetViewInsets);

    await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(CharacterMemoryScreen.addButtonKey));
    await tester.pumpAndSettle();
    expect(find.text('导入记忆'), findsOneWidget);
    expect(find.text('导出记忆'), findsOneWidget);
    await tester.tap(find.text('新增记忆'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), '喜欢无糖乌龙茶。');
    tester.view.viewInsets = const FakeViewPadding(bottom: 375);
    await tester.pumpAndSettle();

    final save = find.widgetWithText(prism.PressSurface, '保存');
    await tester.ensureVisible(save);
    await tester.pumpAndSettle();
    expect(save.hitTestable(), findsOneWidget);
    expect(
      tester.widget<EditableText>(find.byType(EditableText)).focusNode.hasFocus,
      isTrue,
    );
    await tester.tap(save);
    tester.view.resetViewInsets();
    await tester.pumpAndSettle();
    expect(find.text('喜欢无糖乌龙茶。'), findsOneWidget);
    expect(tester.takeException(), isNull);

    await tester.tap(find.text('喜欢无糖乌龙茶。'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), '喜欢无糖茉莉茶。');
    await tester.tap(find.text('置顶记忆'));
    await tester.tap(save);
    await tester.pumpAndSettle();
    final vault = await LunaRustBridge.loadMemoryVault(cardId: role.id);
    expect(vault.entries.single.content, '喜欢无糖茉莉茶。');
    expect(vault.entries.single.pinned, isTrue);
  });

  testWidgets(
    'manual impression refresh prompts overwrite vs keep, and edit dialog offers restore auto',
    (tester) async {
      final role = _role('mem_manual_imp', '朝露');
      await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
      final api = _MemoryApi(
        CharacterMemoryVaultDto(
          cardId: role.id,
          cardName: role.name,
          summary: '手写印象内容。',
          impressionLimit: 560,
          entries: const [],
          recentBackground: const [],
          updatedAtMs: 1,
          totalTurnsIngested: 2,
          manualImpression: true,
          impressionSources: const [
            PortraitSourceDto(
              noteId: 'n1',
              content: '喜欢晨跑',
              faded: false,
            ),
          ],
          dreamTopics: const [],
          lastDreamAtMs: 0,
        ),
      );
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
      await tester.pumpAndSettle();

      expect(find.text('朝露 · 记忆'), findsOneWidget);
      expect(find.text('来源（1）'), findsNothing);

      await tester.tap(find.byKey(CharacterMemoryScreen.refreshSummaryKey));
      await tester.pumpAndSettle();
      expect(find.text('重新生成核心印象'), findsOneWidget);
      expect(find.text('仅整理记忆'), findsOneWidget);
      await tester.tap(find.text('仅整理记忆'));
      await tester.pumpAndSettle();
      expect(api.refreshOverwrites, [false]);

      await tester.tap(find.byKey(CharacterMemoryScreen.editSummaryKey));
      await tester.pumpAndSettle();
      expect(find.text('恢复自动更新'), findsOneWidget);
      await tester.tap(find.text('恢复自动更新'));
      await tester.pumpAndSettle();
      expect(api.refreshOverwrites, [false, true]);
    },
  );

  testWidgets(
    'pending review surfaces in top banner and resolves via comparison sheet',
    (tester) async {
      final role = _role('mem_pending_review', '青柠');
      await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
      final api = _MemoryApi(
        CharacterMemoryVaultDto(
          cardId: role.id,
          cardName: role.name,
          summary: '',
          impressionLimit: 560,
          entries: const [
            MemoryEntryDto(
              id: 'rev-1',
              content: '搬到了杭州',
              editableContent: '搬到了杭州',
              importance: 4,
              pinned: false,
              active: true,
              activation: MemoryActivation.archived,
              pendingReview: true,
              createdAtMs: 2,
              updatedAtMs: 2,
              sourceScope: 'dm',
              origin: 0,
              evidenceCount: 1,
              evidenceOn: '2026-12-12',
              sharedGroupCount: 0,
              previousContent: '住在上海',
            ),
          ],
          recentBackground: const [],
          updatedAtMs: 2,
          totalTurnsIngested: 3,
          manualImpression: false,
          impressionSources: const [],
          dreamTopics: const [
            DreamTopicDto(
              slug: 'travel',
              title: '日常足迹',
              summary: '近期搬迁与通勤变化',
              body: '用户最近从上海搬到了杭州。',
              sourceCount: 2,
              updatedAtMs: 100,
            ),
          ],
          lastDreamAtMs: 100,
        ),
      );
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
      await tester.pumpAndSettle();

      // Pending review is surfaced at the top, not buried inside 已归档.
      expect(find.byKey(MemoryConflictBanner.bannerKey), findsOneWidget);
      expect(find.text('待确认变更（1）'), findsOneWidget);
      expect(find.text('已归档'), findsNothing);
      // Internal L1 dreamTopics stays silent in backend without cluttering UI.
      expect(find.text('主题脉络'), findsNothing);

      await tester.tap(find.byKey(MemoryConflictBanner.bannerKey));
      await tester.pumpAndSettle();
      expect(find.text('原记忆'), findsOneWidget);
      expect(find.text('住在上海'), findsOneWidget);
      expect(find.text('新内容'), findsOneWidget);
      expect(find.text('搬到了杭州'), findsOneWidget);
      await tester.tap(find.text('确认替换'));
      await tester.pumpAndSettle();
      expect(api.resolvedReviews, [('rev-1', true, null)]);
      expect(find.byKey(MemoryConflictBanner.bannerKey), findsNothing);
    },
  );

  testWidgets('search toggle reveals simple memory search without extra filter clutter', (
    tester,
  ) async {
    final role = _role('mem_search_filter', '白露');
    await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
    final api = _MemoryApi(
      CharacterMemoryVaultDto(
        cardId: role.id,
        cardName: role.name,
        summary: '',
        impressionLimit: 560,
        entries: const [
          MemoryEntryDto(
            id: 'e1',
            content: '喜欢抹茶拿铁',
            editableContent: '喜欢抹茶拿铁',
            importance: 3,
            pinned: false,
            active: true,
            activation: MemoryActivation.active,
            pendingReview: false,
            createdAtMs: 1,
            updatedAtMs: 1,
            sourceScope: 'dm',
            origin: 0,
            evidenceCount: 1,
            evidenceOn: '2026-12-10',
            sharedGroupCount: 1,
          ),
          MemoryEntryDto(
            id: 'e2',
            content: '以前养过柯基',
            editableContent: '以前养过柯基',
            importance: 3,
            pinned: false,
            active: true,
            activation: MemoryActivation.faded,
            pendingReview: false,
            createdAtMs: 2,
            updatedAtMs: 2,
            sourceScope: 'group:g1',
            sourceGroupName: '周末群',
            origin: 0,
            evidenceCount: 1,
            evidenceOn: '2026-12-01',
            sharedGroupCount: 0,
          ),
        ],
        recentBackground: const [],
        updatedAtMs: 2,
        totalTurnsIngested: 2,
        manualImpression: false,
        impressionSources: const [],
        dreamTopics: const [],
        lastDreamAtMs: 0,
      ),
    );
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
    await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
    await tester.pumpAndSettle();

    expect(find.text('已共享'), findsOneWidget);
    expect(find.text('周末群'), findsOneWidget);
    expect(find.textContaining('提及'), findsNothing);

    await tester.tap(find.byKey(CharacterMemoryScreen.searchToggleKey));
    await tester.pumpAndSettle();
    await tester.enterText(find.byKey(MemorySearchBar.searchInputKey), '抹茶');
    await tester.pumpAndSettle();
    expect(find.text('喜欢抹茶拿铁'), findsOneWidget);
    expect(find.text('以前养过柯基'), findsNothing);
    await tester.enterText(find.byKey(MemorySearchBar.searchInputKey), '');
    await tester.pumpAndSettle();
    expect(find.text('以前养过柯基'), findsOneWidget);
  });

  testWidgets(
    'MemoryCollectionScreen shows visible count and pending review indicator',
    (tester) async {
      final role = _role('mem_collection_badge', '霜降');
      await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
      final api = _MemoryApi(
        CharacterMemoryVaultDto(
          cardId: role.id,
          cardName: role.name,
          summary: '',
          impressionLimit: 560,
          entries: const [],
          recentBackground: const [],
          updatedAtMs: 0,
          totalTurnsIngested: 0,
          manualImpression: false,
          impressionSources: const [],
          dreamTopics: const [],
          lastDreamAtMs: 0,
        ),
      )..summaryCount = const MemoryVaultCountDto(
          visibleCount: 4,
          pendingReviewCount: 2,
        );
      addTearDown(LunaRustBridge.useMockMemoryApi(api));

      await tester.pumpWidget(const MaterialApp(home: MemoryCollectionScreen()));
      await tester.pumpAndSettle();
      expect(find.text('4 条 · 2 待确认'), findsWidgets);
    },
  );

  testWidgets(
    'GroupMemoryScreen deletes lore/relations and revokes shared notes cleanly',
    (tester) async {
      final api = _MemoryApi(
        const CharacterMemoryVaultDto(
          cardId: 'c1',
          cardName: '星河',
          summary: '',
          impressionLimit: 560,
          entries: [],
          recentBackground: [],
          updatedAtMs: 0,
          totalTurnsIngested: 0,
          manualImpression: false,
          impressionSources: [],
          dreamTopics: [],
          lastDreamAtMs: 0,
        ),
      )..groupVault = const GroupMemoryVaultDto(
          groupId: 'g1',
          lore: [
            GroupLoreDto(loreId: 'l1', content: '周五晚上一起开黑', updatedAtMs: 1),
          ],
          relations: [
            GroupRelationDto(
              fromCardId: 'c1',
              fromName: '星河',
              toCardId: 'c2',
              toName: '山茶',
              impression: '经常互怼但很默契',
              updatedAtMs: 1,
            ),
          ],
          sharedNotes: [
            GroupSharedNoteDto(
              cardId: 'c1',
              cardName: '星河',
              noteId: 'n1',
              summary: '喜欢晴天散步',
              evidenceOn: '2026-12-10',
            ),
          ],
        );
      addTearDown(LunaRustBridge.useMockMemoryApi(api));

      await tester.pumpWidget(
        const MaterialApp(home: GroupMemoryScreen(groupId: 'g1')),
      );
      await tester.pumpAndSettle();
      expect(find.text('群内记忆'), findsOneWidget);
      expect(find.text('成员印象'), findsOneWidget);
      expect(find.text('已共享的私聊记忆'), findsOneWidget);
      expect(find.text('周五晚上一起开黑'), findsOneWidget);
      expect(find.text('经常互怼但很默契'), findsOneWidget);
      expect(find.text('喜欢晴天散步'), findsOneWidget);

      await tester.tap(find.byTooltip('删除群内记忆'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('删除'));
      await tester.pumpAndSettle();
      expect(api.deletedLore, ['l1']);

      await tester.tap(find.byTooltip('删除成员印象'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('删除'));
      await tester.pumpAndSettle();
      expect(api.deletedRelations, [('c1', 'c2')]);

      await tester.tap(find.text('撤销共享'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('撤销'));
      await tester.pumpAndSettle();
      expect(api.revokedNotes, hasLength(1));
      expect(api.revokedNotes.single.$1, 'c1');
      expect(api.revokedNotes.single.$2, 'n1');
      expect(api.revokedNotes.single.$3, isEmpty);
    },
  );

  testWidgets(
    'DmChatSearchScreen debounces queries and filters by speaker',
    (tester) async {
      final api = _MemoryApi(
        const CharacterMemoryVaultDto(
          cardId: 'c1',
          cardName: '星河',
          summary: '',
          impressionLimit: 560,
          entries: [],
          recentBackground: [],
          updatedAtMs: 0,
          totalTurnsIngested: 0,
          manualImpression: false,
          impressionSources: [],
          dreamTopics: [],
          lastDreamAtMs: 0,
        ),
      );
      addTearDown(LunaRustBridge.useMockMemoryApi(api));

      final resolved = LunaThemeResolver.resolve(
        lunaDefaultAppearance.copyWith(
          surfaceStyle: 'standard',
          chatBgImagePath: '',
          settingsBgImagePath: '',
        ),
        platformBrightness: Brightness.light,
      );
      await tester.pumpWidget(
        MaterialApp(
          localizationsDelegates: lunaLocalizationsDelegates,
          supportedLocales: const [Locale('zh'), Locale('en')],
          theme: resolved.materialTheme,
          builder: (context, child) =>
              LunaPrismHost(resolved: resolved, child: child ?? const SizedBox()),
          home: const DmChatSearchScreen(
            conversationId: 'conv_dm',
            cardId: 'c1',
            cardName: '星河',
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.enterText(find.byKey(DmChatSearchScreen.inputKey), '海边');
      await tester.pump(const Duration(milliseconds: 220));
      await tester.pumpAndSettle();
      expect(find.text('我周末想去海边吹风'), findsOneWidget);
      expect(find.text('海边不错，记得带件外套'), findsOneWidget);

      await tester.tap(find.text('我').first);
      await tester.pumpAndSettle();
      expect(find.text('我周末想去海边吹风'), findsOneWidget);
      expect(find.text('海边不错，记得带件外套'), findsNothing);
      expect(api.dmSearches.last, ('海边', 'user'));
    },
  );

  testWidgets(
    'group revoke publishes refreshed active vault and audience-only edit refreshes non-active role immediately',
    (tester) async {
      final activeRole = _role('active_role_share', '星河');
      final nonActiveRole = _role('other_role_share', '山茶');
      await LunaRustBridge.saveCharacterCardEntry(activeRole, setActive: true);
      await LunaRustBridge.saveCharacterCardEntry(
        nonActiveRole,
        setActive: false,
      );

      final api = _MemoryApi(
        CharacterMemoryVaultDto(
          cardId: activeRole.id,
          cardName: activeRole.name,
          summary: '',
          impressionLimit: 560,
          entries: const [
            MemoryEntryDto(
              id: 'n_active',
              content: '喜欢晴天散步',
              editableContent: '喜欢晴天散步',
              importance: 4,
              pinned: false,
              active: true,
              activation: MemoryActivation.active,
              pendingReview: false,
              createdAtMs: 1,
              updatedAtMs: 1,
              sourceScope: 'dm',
              origin: 0,
              evidenceCount: 1,
              evidenceOn: '2026-12-10',
              sharedGroupCount: 1,
            ),
          ],
          recentBackground: const [],
          updatedAtMs: 10,
          totalTurnsIngested: 1,
          manualImpression: false,
          impressionSources: const [],
          dreamTopics: const [],
          lastDreamAtMs: 0,
        ),
      )..groupVault = GroupMemoryVaultDto(
          groupId: 'g1',
          lore: const [],
          relations: const [],
          sharedNotes: [
            GroupSharedNoteDto(
              cardId: activeRole.id,
              cardName: activeRole.name,
              noteId: 'n_active',
              summary: '喜欢晴天散步',
              evidenceOn: '2026-12-10',
            ),
          ],
        );
      addTearDown(LunaRustBridge.useMockMemoryApi(api));

      // Seed activeCharacterMemory before revoking from GroupMemoryScreen.
      await LunaRustBridge.loadMemoryVault(cardId: activeRole.id);
      expect(
        LunaRustBridge.activeCharacterMemory.value.entries.single.sharedGroupCount,
        1,
      );

      await tester.pumpWidget(
        const MaterialApp(home: GroupMemoryScreen(groupId: 'g1')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('撤销共享'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('撤销'));
      await tester.pumpAndSettle();
      expect(
        LunaRustBridge.activeCharacterMemory.value.entries.single.sharedGroupCount,
        0,
      );
      expect(
        LunaRustBridge.activeCharacterMemory.value.updatedAtMs,
        greaterThan(10),
      );

      // Now open a non-active role and toggle audience only (content & pin unchanged).
      api.vault = CharacterMemoryVaultDto(
        cardId: nonActiveRole.id,
        cardName: nonActiveRole.name,
        summary: '',
        impressionLimit: 560,
        entries: const [
          MemoryEntryDto(
            id: 'n_other',
            content: '喜欢听爵士乐',
            editableContent: '喜欢听爵士乐',
            importance: 4,
            pinned: false,
            active: true,
            activation: MemoryActivation.active,
            pendingReview: false,
            createdAtMs: 2,
            updatedAtMs: 2,
            sourceScope: 'dm',
            origin: 0,
            evidenceCount: 1,
            evidenceOn: '2026-12-12',
            sharedGroupCount: 1,
          ),
        ],
        recentBackground: const [],
        updatedAtMs: 20,
        totalTurnsIngested: 1,
        manualImpression: false,
        impressionSources: const [],
        dreamTopics: const [],
        lastDreamAtMs: 0,
      );
      await tester.pumpWidget(
        MaterialApp(home: CharacterMemoryScreen(cardId: nonActiveRole.id)),
      );
      await tester.pumpAndSettle();
      expect(find.text('已共享'), findsOneWidget);

      await tester.tap(find.text('喜欢听爵士乐'));
      await tester.pumpAndSettle();
      final weekendSwitch = find.byWidgetPredicate(
        (w) => w is LunaGlassSwitch && w.semanticsLabel == '允许分享到周末群',
      );
      await tester.tap(weekendSwitch);
      await tester.pumpAndSettle();
      await tester.tap(find.widgetWithText(prism.PressSurface, '保存'));
      await tester.pumpAndSettle();

      expect(api.revokedNotes.last.$1, nonActiveRole.id);
      expect(api.revokedNotes.last.$2, 'n_other');
      expect(api.revokedNotes.last.$3, isEmpty);
      expect(find.text('已共享'), findsNothing);
    },
  );

  testWidgets('clear menu action is enabled when only dreamTopics exist', (
    tester,
  ) async {
    final role = _role('mem_dream_only_clear', '青苔');
    await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
    final api = _MemoryApi(
      CharacterMemoryVaultDto(
        cardId: role.id,
        cardName: role.name,
        summary: '',
        impressionLimit: 560,
        entries: const [],
        recentBackground: const [],
        updatedAtMs: 1,
        totalTurnsIngested: 0,
        manualImpression: false,
        impressionSources: const [],
        dreamTopics: const [
          DreamTopicDto(
            slug: 'coffee',
            title: '咖啡口味',
            summary: '偏爱浅烘手冲',
            body: '对方偏爱浅烘手冲咖啡。',
            sourceCount: 1,
            updatedAtMs: 1,
          ),
        ],
        lastDreamAtMs: 1,
      ),
    );
    addTearDown(LunaRustBridge.useMockMemoryApi(api));

    await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(CharacterMemoryScreen.moreMenuKey));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(CharacterMemoryScreen.clearAllKey));
    await tester.pumpAndSettle();
    expect(find.text('清空「青苔」的记忆？'), findsOneWidget);
  });

  testWidgets(
    'pending review stays open and keeps item when resolve fails',
    (tester) async {
      final role = _role('mem_review_fail', '若竹');
      await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
      final api = _MemoryApi(
        CharacterMemoryVaultDto(
          cardId: role.id,
          cardName: role.name,
          summary: '',
          impressionLimit: 560,
          entries: const [
            MemoryEntryDto(
              id: 'rev-fail-1',
              content: '改住苏州',
              editableContent: '改住苏州',
              importance: 4,
              pinned: false,
              active: true,
              activation: MemoryActivation.archived,
              pendingReview: true,
              createdAtMs: 2,
              updatedAtMs: 2,
              sourceScope: 'dm',
              origin: 0,
              evidenceCount: 1,
              evidenceOn: '2026-12-12',
              sharedGroupCount: 0,
              previousContent: '住在南京',
            ),
          ],
          recentBackground: const [],
          updatedAtMs: 2,
          totalTurnsIngested: 1,
          manualImpression: false,
          impressionSources: const [],
          dreamTopics: const [],
          lastDreamAtMs: 0,
        ),
      )..resolveReviewError = StateError('boom');
      addTearDown(LunaRustBridge.useMockMemoryApi(api));

      await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(MemoryConflictBanner.bannerKey));
      await tester.pumpAndSettle();
      await tester.tap(find.text('确认替换'));
      await tester.pumpAndSettle();

      // Sheet and item remain because resolve failed (no silent false success).
      expect(find.text('改住苏州'), findsWidgets);
      expect(find.text('无法处理待确认变更'), findsOneWidget);
      expect(find.byKey(MemoryConflictBanner.bannerKey), findsOneWidget);
    },
  );

  testWidgets(
    'CharacterMemoryScreen paginates entries and searches across unloaded pages',
    (tester) async {
      final role = _role('mem_paginated_role', '清茶');
      await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
      final entries = [
        for (int i = 0; i < 65; i++)
          MemoryEntryDto(
            id: 'entry_$i',
            content: i == 64 ? '只有最后一页才有的青提' : '日常记忆 #$i',
            editableContent: i == 64 ? '只有最后一页才有的青提' : '日常记忆 #$i',
            importance: 3,
            pinned: false,
            active: true,
            activation: MemoryActivation.active,
            pendingReview: false,
            createdAtMs: 1000 - i,
            updatedAtMs: 1000 - i,
            sourceScope: 'dm',
            origin: 1,
            evidenceCount: 1,
            evidenceOn: '2026-12-30',
            sharedGroupCount: 0,
          ),
      ];
      final api = _MemoryApi(
        CharacterMemoryVaultDto(
          cardId: role.id,
          cardName: role.name,
          summary: '',
          impressionLimit: 560,
          entries: entries,
          recentBackground: const [],
          updatedAtMs: 1,
          totalTurnsIngested: 0,
          manualImpression: false,
          impressionSources: const [],
          dreamTopics: const [],
          lastDreamAtMs: 0,
        ),
      );
      addTearDown(LunaRustBridge.useMockMemoryApi(api));

      await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
      await tester.pumpAndSettle();

      expect(find.text('日常记忆 #0'), findsOneWidget);
      expect(find.text('只有最后一页才有的青提'), findsNothing);
      final scrollable = find.byType(Scrollable).first;
      await tester.drag(scrollable, const Offset(0, -10000));
      await tester.pumpAndSettle();
      // Auto-load on scroll near bottom loads page 2 without duplicates.
      await tester.scrollUntilVisible(find.text('只有最后一页才有的青提'), 400);
      expect(find.text('只有最后一页才有的青提'), findsOneWidget);
      expect(find.byKey(CharacterMemoryScreen.loadMoreKey), findsNothing);

      // Search filters across pages at offset 0.
      await tester.drag(scrollable, const Offset(0, 10000));
      await tester.pumpAndSettle();
      final searchToggle = find.byKey(CharacterMemoryScreen.searchToggleKey);
      await Scrollable.ensureVisible(
        tester.element(searchToggle),
        alignment: 0.5,
      );
      await tester.pumpAndSettle();
      await tester.tap(searchToggle);
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(const Key('luna_memory_search_input')),
        '青提',
      );
      await tester.pumpAndSettle();
      expect(find.text('只有最后一页才有的青提'), findsOneWidget);
      expect(find.text('日常记忆 #0'), findsNothing);
    },
  );

  testWidgets('GroupMemoryScreen paginates lore and relations independently', (
    tester,
  ) async {
    final role = _role('grp_mem_role', '阿满');
    await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
    final api = _MemoryApi(
      CharacterMemoryVaultDto(
        cardId: role.id,
        cardName: role.name,
        summary: '',
        impressionLimit: 560,
        entries: const [],
        recentBackground: const [],
        updatedAtMs: 1,
        totalTurnsIngested: 0,
        manualImpression: false,
        impressionSources: const [],
        dreamTopics: const [],
        lastDreamAtMs: 0,
      ),
    )..groupVault = GroupMemoryVaultDto(
        groupId: 'grp_page',
        lore: [
          for (int i = 0; i < 55; i++)
            GroupLoreDto(
              loreId: 'l_$i',
              content: '群梗 #$i',
              updatedAtMs: 500 - i,
            ),
        ],
        relations: [
          for (int i = 0; i < 52; i++)
            GroupRelationDto(
              fromCardId: 'a_$i',
              fromName: '甲$i',
              toCardId: 'b_$i',
              toName: '乙$i',
              impression: '印象 #$i',
              updatedAtMs: 500 - i,
            ),
        ],
        sharedNotes: const [],
      );
    addTearDown(LunaRustBridge.useMockMemoryApi(api));

    await tester.pumpWidget(
      const MaterialApp(home: GroupMemoryScreen(groupId: 'grp_page')),
    );
    await tester.pumpAndSettle();

    final loreMore = find.byKey(GroupMemoryScreen.loreMoreKey);
    await Scrollable.ensureVisible(tester.element(loreMore), alignment: 0.5);
    await tester.pumpAndSettle();
    expect(find.text('加载更多（还有 5 条）'), findsOneWidget);
    await tester.tap(loreMore);
    await tester.pumpAndSettle();
    expect(find.text('群梗 #54'), findsOneWidget);
    expect(find.byKey(GroupMemoryScreen.loreMoreKey), findsNothing);

    final relMore = find.byKey(GroupMemoryScreen.relationsMoreKey);
    await tester.scrollUntilVisible(relMore, 400);
    await Scrollable.ensureVisible(tester.element(relMore), alignment: 0.5);
    await tester.pumpAndSettle();
    expect(find.text('加载更多（还有 2 条）'), findsOneWidget);
    await tester.tap(relMore);
    await tester.pumpAndSettle();
    expect(find.text('印象 #51'), findsOneWidget);
    expect(find.byKey(GroupMemoryScreen.relationsMoreKey), findsNothing);
  });
}
