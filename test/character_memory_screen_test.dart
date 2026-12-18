import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:luna/screens/character_memory_screen.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_prism.dart' as prism;

CharacterCardDto _role(String id, String name) => CharacterCardDto(
  id: id,
  name: name,
  remarkName: '',
  description: '',
  characterSetting: '',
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
  Object? refreshError;
  VoidCallback? beforeRefresh;
  int _request = 0;

  void _update({
    List<MemoryEntryDto>? entries,
    List<RecentMemoryBackgroundDto>? background,
    String? summary,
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
    );
  }

  @override
  Future<NoteDetailDto> crateApiCharacterMemoryMemoryDetail({
    required String cardId,
    required String entryId,
  }) async => const NoteDetailDto(
    source: '私聊 · 2026-12-12',
    evidence: '只和你说过',
    audience: [],
  );

  @override
  Future<CharacterMemoryVaultDto> crateApiCharacterMemoryLoadCharacterMemory({
    required String cardId,
    required String today,
  }) async => vault;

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
  }) {
    refreshes.add((cardId, requestId));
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
        ),
      ],
      recentBackground: firstVault.recentBackground,
      updatedAtMs: firstVault.updatedAtMs + 1,
      totalTurnsIngested: firstVault.totalTurnsIngested,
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
            ),
          ],
          recentBackground: [],
          updatedAtMs: 1,
          totalTurnsIngested: 1,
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
    await tester.tap(find.text('星标置顶'));
    await tester.tap(save);
    await tester.pumpAndSettle();
    final vault = await LunaRustBridge.loadMemoryVault(cardId: role.id);
    expect(vault.entries.single.content, '喜欢无糖茉莉茶。');
    expect(vault.entries.single.pinned, isTrue);
  });
}
