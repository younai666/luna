import 'package:clock/clock.dart';

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/luna_chat_engine.dart';
import 'package:luna/luna_chat_screen.dart';
import 'package:luna/luna_home_page.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/luna_chat_list_screen.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_voice.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/image_generation.dart';
import 'package:luna/src/rust/api/private_chat.dart';
import 'package:luna/src/rust/api/proactive.dart' show BackgroundInboxEventDto;
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/api/stickers.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_top_status_pill.dart';

import 'support/luna_test_io.dart';
import 'support/private_chat_fixture.dart';

class _ChatFixture {
  final retainedStarts = <int>[];
  final calls =
      <
        ({
          String conversationId,
          List<ChatTurnInput> messages,
          ChatInteractionContextDto interactionContext,
          ChatTimeContextDto? timeContext,
          String? systemPromptOverride,
          Completer<ChatReplyResultDto?> result,
        })
      >[];

  Future<ChatReplyResultDto?> complete({
    required String conversationId,
    required List<ChatTurnInput> messages,
    required int retainedStart,
    required String cardId,
    required int? requestId,
    required ChatInteractionContextDto interactionContext,
    ChatTimeContextDto? timeContext,
    String? systemPromptOverride,
  }) {
    final result = Completer<ChatReplyResultDto?>();
    retainedStarts.add(retainedStart);
    calls.add((
      conversationId: conversationId,
      messages: messages,
      interactionContext: interactionContext,
      timeContext: timeContext,
      systemPromptOverride: systemPromptOverride,
      result: result,
    ));
    return result.future;
  }
}

class _MemoryFixture implements RustLibApi {
  _MemoryFixture(this.storageRoot, {this.restoredPendingUsers = false});

  final String storageRoot;
  final bool restoredPendingUsers;
  final observers = <Completer<MemoryMaintenanceDto>>[];
  final observerCalls =
      <({String conversation, int? request, bool flushTail})>[];
  final cancelled = <int>{};
  final indexed = <MemoryHistoryMessageDto>[];
  final syncs = <MemoryHistorySyncDto>[];
  final firstCheckpointRead = Completer<void>();
  int checkpointReads = 0;
  int? timedCount;
  int retainedStart = 0;
  int cancelledRequests = 0;
  int _requestId = 0;

  MemoryCheckpointDto get _checkpoint => MemoryCheckpointDto(
    recalledCount: indexed.where((m) => m.recalled).length,
    indexedCount: indexed.length,
    timedCount: timedCount ?? indexed.length,
    lastMessageId: indexed.lastOrNull?.id ?? '',
    lastSentAtMs: indexed.lastOrNull?.sentAtMs ?? 0,
    lastIsUser: indexed.lastOrNull?.isUser ?? false,
    historyVersion: 0,
    retainedStart: retainedStart,
  );

  @override
  Future<void> crateApiCharacterMemoryReconcileMemoryHistory({
    required List<String> conversationIds,
  }) async {}

  @override
  Future<MemoryCheckpointDto> crateApiCharacterMemoryReadMemoryCheckpoint({
    required String conversationId,
    required String cardId,
  }) async {
    checkpointReads++;
    if (checkpointReads == 1) firstCheckpointRead.complete();
    return _checkpoint;
  }

  @override
  Future<MemoryCheckpointDto>
  crateApiCharacterMemorySyncConversationMemoryHistory({
    required MemoryHistorySyncDto history,
  }) async {
    final available = {
      for (final message in privateChatFixture(
        storageRoot,
      ).messages[history.conversationId]!)
        if (message.replyTurnId == null ||
            (restoredPendingUsers && message.sender == PrivateChatSender.user))
          message.id,
    };
    expect(
      available,
      containsAll(history.messages.map((message) => message.id)),
    );
    syncs.add(history);
    if (history.reset) {
      indexed.clear();
      timedCount = null;
    } else if (timedCount case final count?) {
      final next = count + history.localMinutes.length;
      timedCount = next == indexed.length ? null : next;
    }
    indexed.addAll(history.messages);
    return _checkpoint;
  }

  final retractions = <List<String>>[];
  @override
  Future<MemoryCheckpointDto?> crateApiCharacterMemorySyncMemoryRetractions({
    required String cardId,
    required String conversationId,
    required List<String> messageIds,
    required int historyVersion,
  }) async {
    retractions.add(messageIds);
    for (final id in messageIds) {
      final i = indexed.indexWhere((m) => m.id == id);
      final m = indexed[i];
      indexed[i] = MemoryHistoryMessageDto(
        id: id,
        isUser: m.isUser,
        content: '',
        images: 0,
        recalled: true,
        sentAtMs: m.sentAtMs,
        localDate: m.localDate,
        localMinute: m.localMinute,
      );
    }
    return _checkpoint;
  }

  @override
  Future<MemoryMaintenanceDto>
  crateApiCharacterMemoryObserveConversationMemory({
    required String conversationId,
    required String cardId,
    required String today,
    int? requestId,
    required bool flushTail,
  }) {
    final observer = Completer<MemoryMaintenanceDto>();
    observerCalls.add((
      conversation: conversationId,
      request: requestId,
      flushTail: flushTail,
    ));
    observers.add(observer);
    return observer.future;
  }

  @override
  Future<CharacterMemoryVaultDto> crateApiCharacterMemoryLoadCharacterMemory({
    required String cardId,
    required String today,
  }) async => LunaRustBridge.activeCharacterMemory.value;

  @override
  int crateApiLunaCoreStartLunaRequest() => ++_requestId;

  @override
  void crateApiLunaCoreCancelLunaRequest({required int id}) {
    cancelledRequests++;
    cancelled.add(id);
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _ImageFixture implements RustLibApi {
  final result = Completer<GeneratedImageResultDto>();
  String? requestedCardId;

  @override
  int crateApiLunaCoreStartLunaRequest() => 1;

  @override
  void crateApiLunaCoreCancelLunaRequest({required int id}) {}

  @override
  Future<GeneratedImageResultDto> crateApiImageGenerationGenerateLunaImage({
    required String prompt,
    required bool isGif,
    ChatImageInput? referenceImage,
    String? apiKeyOverride,
    String? cardId,
  }) {
    requestedCardId = cardId;
    return result.future;
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

ChatReplyResultDto _reply(
  List<String> segments, {
  int? followupDelay,
  bool sustain = false,
  int status = 200,
  String? error,
  String? reactionEmoji,
  String? replyToMessageId,
  List<ReplySegmentQuoteDto>? segmentQuotes,
  int latencyMs = 20,
  int? cachedInputTokens,
  int? totalInputTokens,
  bool silentCompletion = false,
  bool? snapshot,
  RecallDirectiveDto? recallDirective,
  ImageGenDirectiveDto? imageGenRequest,
  ReplyTypingRhythm typingRhythm = ReplyTypingRhythm.steady,
}) => ChatReplyResultDto(
  snapshotRequested: snapshot,
  followupDelaySec: followupDelay,
  followupSustain: sustain,
  ok: error == null,
  statusCode: status,
  latencyMs: latencyMs,
  cachedInputTokens: cachedInputTokens,
  totalInputTokens: totalInputTokens,
  replyText: segments.join('\n'),
  segments: segments,
  postImageSegments: const [],
  reactionEmoji: reactionEmoji,
  silentCompletion: silentCompletion,
  replyToMessageId: replyToMessageId,
  segmentQuotes: segmentQuotes,
  recallDirective: recallDirective,
  imageGenRequest: imageGenRequest,
  typingRhythm: typingRhythm,
  memoryUnavailable: false,
  errorMessage: error ?? '',
  usedModel: 'fixture',
  reasoningEffort: ReasoningEffort.off,
);

Finder _retry(String id) => find.byKey(LunaChatFeed.retryButtonKey(id));

List<LunaChatMessage> _feedMessages(WidgetTester tester) =>
    tester.widget<LunaChatFeed>(find.byType(LunaChatFeed)).messages;

LunaTopPillStatus _pillStatus(WidgetTester tester) => tester
    .widget<LunaTopStatusLiquidPill>(find.byType(LunaTopStatusLiquidPill))
    .effectiveStatus;

CharacterCardDto _extraRole(String id, String name) => CharacterCardDto(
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

void _withTwoRoles(String secondId, String secondName) {
  final original = LunaRustBridge.personaLibrary.value;
  final defaultCard = original.cards.first;
  LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
    activeCardId: defaultCard.id,
    cards: [defaultCard, _extraRole(secondId, secondName)],
  );
  addTearDown(() => LunaRustBridge.personaLibrary.value = original);
}

Future<void> _switchToRole(WidgetTester tester, String cardId) async {
  await tester.tap(find.byKey(LunaChatScreen.backButtonKey));
  await tester.pumpAndSettle();
  await tester.tap(find.byKey(LunaChatListScreen.roleTileKey(cardId)));
  await tester.pumpAndSettle();
  await waitForComposer(tester);
}

Future<void> _mount(
  WidgetTester tester,
  _ChatFixture fixture, {
  String? cardId,
  bool settleAfterOpen = true,
}) async {
  await tester.runAsync(() async {
    final loading = readPrivateHistory();
    await tester.pumpWidget(
      MaterialApp(
        theme: buildLunaTheme(),
        home: LunaHomePage(chatCompletion: fixture.complete),
      ),
    );
    await loading;
  });
  await tester.pumpAndSettle();
  final targetCardId = cardId ?? LunaRustBridge.activeCharacterCard.id;
  final tile = find.byKey(LunaChatListScreen.roleTileKey(targetCardId));
  await pumpUntilIo(tester, () => tile.evaluate().isNotEmpty);
  await tester.tap(tile);
  await tester.pumpAndSettle();
  await waitForComposer(tester);
  if (settleAfterOpen) await tester.pumpAndSettle();
}

const _mergeWindow = Duration(milliseconds: 2200);

Future<void> _send(
  WidgetTester tester,
  String text, {
  bool waitForMerge = true,
}) async {
  await tester.enterText(find.byType(TextField), text);
  await tester.pump();
  await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
  await tester.pump();
  if (waitForMerge) {
    await tester.pump(_mergeWindow);
    await tester.pump();
  }
}

Future<void> _lifecycle(WidgetTester tester, AppLifecycleState state) async {
  await tester.binding.defaultBinaryMessenger.handlePlatformMessage(
    SystemChannels.lifecycle.name,
    SystemChannels.lifecycle.codec.encodeMessage(state.toString()),
    (_) {},
  );
}

Future<void> _finishMotion(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(seconds: 10));
  await tester.pumpAndSettle();
}

Future<void> _flush(WidgetTester tester) async {
  bool? saved;
  unawaited(LunaChatStorage.flushPending().then((value) => saved = value));
  // Disk writes finish on an isolate, then resume in the widget test zone.
  for (var i = 0; i < 100 && saved == null; i++) {
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 10)),
    );
    await tester.pump();
  }
  expect(saved, isTrue);
}

Future<void> _waitFor(bool Function() ready) async {
  for (var i = 0; i < 320 && !ready(); i++) {
    await Future<void>.delayed(const Duration(milliseconds: 25));
  }
  expect(ready(), isTrue);
}

void main() {
  testWidgets('AI speaks first but the caller owns one record after hangup', (
    tester,
  ) async {
    final dir = Directory.systemTemp.createTempSync('luna_call_feed_');
    LunaChatStorage.storageDirOverride = dir.path;
    addTearDown(() {
      LunaVoice.activeCall = null;
      LunaChatStorage.resetForTest();
      dir.deleteSync(recursive: true);
    });
    const call = 'call_123';
    final card = LunaRustBridge.activeCharacterCard.id;
    final fixture = _ChatFixture();
    await _mount(tester, fixture);
    final engine = tester
        .widget<LunaChatScreen>(find.byType(LunaChatScreen))
        .engine;
    LunaVoice.activeCall = call;
    await tester.runAsync(() async {
      await engine.appendCallLine(card, call, '喂？', user: false);
      await engine.appendCallLine(card, call, '嗨。', user: true);
      await engine.appendCallLine(card, call, '测试我什么？', user: false);
    });
    await tester.pumpAndSettle();
    expect(engine.visibleMessagesForCard(card), isEmpty);
    expect(engine.callHistory(card, call).turns.map((m) => m.role), [
      'assistant',
      'user',
      'assistant',
    ]);

    LunaVoice.activeCall = null;
    await tester.runAsync(
      () => engine.finishCall(
        card,
        call,
        const Duration(seconds: 65),
        userInitiated: true,
      ),
    );
    await tester.pumpAndSettle();
    final label = find.text('通话时长 01:05');
    expect(label, findsOneWidget);
    expect(
      tester.getCenter(label).dx,
      greaterThan(tester.getCenter(find.byType(LunaChatFeed)).dx),
    );
    expect(find.byKey(LunaChatFeed.userBubbleKey(call)), findsOneWidget);
    expect(find.text('喂？'), findsNothing);
    expect(find.text('嗨。'), findsNothing);
    expect(find.text('测试我什么？'), findsNothing);
    final history = await readWidgetPrivateHistory(tester);
    final rows = history!.messagesByConversation.values.single;
    expect(rows.last.isCallRecord, isTrue);
    expect(LunaChatStorage.messagesForMemory(rows).map((m) => m.text), [
      '喂？',
      '嗨。',
      '测试我什么？',
    ]);
    expect(engine.callHistory(card, 'call_next').turns, hasLength(3));
    await _send(tester, '然后呢');
    await pumpUntilIo(tester, () => fixture.calls.isNotEmpty);
    final context = fixture.calls.single.messages;
    final contextBubbles = context
        .expand((m) => m.bubbles ?? const <ChatBubbleInput>[])
        .toList();
    expect(
      contextBubbles.any(
        (b) => b.kind == ChatBubbleKind.call && b.text == '测试我什么？',
      ),
      isTrue,
    );
    expect(contextBubbles.any((b) => b.text.contains('[通话]')), isFalse);
    expect(contextBubbles.any((b) => b.text.contains('通话时长')), isFalse);
    expect(
      contextBubbles.where((b) => b.isCurrentTurn).map((b) => b.messageId),
      [engine.conversationEntryMessageId],
    );
    fixture.calls.single.result.complete(_reply(['继续']));
    await _finishMotion(tester);
    await _flush(tester);
    await tester.pumpWidget(const SizedBox.shrink());
    await readDurableDrafts(tester);
  });

  test(
    'old and new calls restore by call ID across pages, keeping shared photos',
    () async {
      final dir = Directory.systemTemp.createTempSync('luna_call_restore_');
      LunaChatStorage.storageDirOverride = dir.path;
      addTearDown(() {
        LunaChatStorage.resetForTest();
        dir.deleteSync(recursive: true);
      });
      final card = LunaRustBridge.activeCharacterCard.id;
      const id = 'chat_1';
      const count = LunaPrivateChatStorage.pageSize + 5;
      await seedPrivateHistory(
        LunaChatHistorySnapshot(
          conversations: [
            LunaConversationSummary(id: id, title: '通话', characterCardId: card),
          ],
          messagesByConversation: {
            id: [
              const LunaChatMessage(
                id: 'before',
                sender: LunaMessageSender.ai,
                text: '通话前',
              ),
              const LunaChatMessage(
                id: 'old',
                sender: LunaMessageSender.ai,
                callId: 'call_old',
                text: '喂？',
              ),
              const LunaChatMessage(
                id: 'photo',
                sender: LunaMessageSender.user,
                callId: 'call_old',
                photos: [LunaPickedPhoto(path: 'photo.jpg', name: 'photo.jpg')],
              ),
              const LunaChatMessage(
                id: 'between',
                sender: LunaMessageSender.user,
                text: '文字',
              ),
              for (var i = 0; i < count; i++)
                LunaChatMessage(
                  id: 'msg_$i',
                  sender: LunaMessageSender.ai,
                  callId: 'call_old',
                  text: '转写$i',
                ),
            ],
          },
          conversationSeq: 1,
          messageSeq: count,
          activeConversationId: id,
        ),
      );
      final engine = LunaChatEngine();
      await engine.enterRoleChat(card);
      await engine.finishCall(
        card,
        'call_2',
        Duration.zero,
        userInitiated: true,
      );
      await engine.appendCallLine(card, 'call_3', '你好', user: true);
      await engine.finishCall(
        card,
        'call_3',
        const Duration(hours: 1),
        userInitiated: false,
      );
      engine.dispose();
      final memory = _MemoryFixture(dir.path);
      addTearDown(LunaRustBridge.useMockMemoryApi(memory));
      final restored = LunaChatEngine();
      addTearDown(restored.dispose);
      await restored.enterRoleChat(card);
      final feed = restored.visibleMessagesForCard(card);
      expect(feed.map((m) => m.id), [
        'before',
        'photo',
        'between',
        'call_old',
        'call_2',
        'call_3',
      ]);
      expect(feed[1].photos.single.name, 'photo.jpg');
      expect(feed[3].isUser, isTrue);
      expect(feed[3].text, '语音通话');
      expect(feed[4].text, '通话时长 00:00');
      expect(feed.last.isUser, isFalse);
      expect(feed.last.text, '通话时长 01:00:00');
      await _waitFor(() => memory.indexed.length >= count + 5);
      expect(memory.indexed, hasLength(count + 5));
      expect(memory.indexed.last.content, '你好');
      expect(memory.indexed.any((m) => m.content.contains('通话时长')), isFalse);
    },
  );

  testWidgets(
    'a queued inbox event cannot overtake a foreground reply or replay',
    (tester) async {
      final card = LunaRustBridge.activeCharacterCard.id;
      final events = <BackgroundInboxEventDto>[];
      LunaRustBridge.listInboxEventsOverrideForTest = () async => [...events];
      LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async =>
          events.removeWhere((e) => ids.contains(e.eventId));
      addTearDown(LunaRustBridge.resetProactiveTestOverrides);
      final fixture = _ChatFixture();
      final engine = LunaChatEngine(chatCompletion: fixture.complete);
      addTearDown(engine.dispose);
      await tester.pump();
      await engine.enterRoleChat(card);
      expect(
        engine.sendMessage(
          cardId: card,
          scope: engine.composerScopeForCard(card),
          message: const LunaOutgoingMessage(text: '早呀', photos: []),
          photos: const [],
          quoteId: null,
        ),
        isTrue,
      );
      await tester.pump(_mergeWindow);
      await tester.pump();
      final request = fixture.calls.single;
      events.add(
        BackgroundInboxEventDto(
          seq: 1,
          eventId: 'parallel',
          kind: 'proactive',
          cardId: card,
          conversationId: request.conversationId,
          aiSegments: const ['刚看到小猫'],
          postImageSegments: const [],
          segmentQuotes: const [],
          typingRhythm: ReplyTypingRhythm.steady,
          generatedImageIsSpriteSheet: false,
          createdAtMs: clock.now().millisecondsSinceEpoch - 1,
          localOffsetMinutes: 480,
          ok: true,
          errorMessage: '',
        ),
      );
      await engine.syncBackgroundInbox();
      await tester.pump();
      Iterable<String> texts() =>
          engine.visibleMessagesForCard(card).map((m) => m.text);
      expect(texts(), ['早呀']);
      expect(events, isEmpty);
      request.result.complete(_reply(['早呀！']));
      await tester.pump();
      await tester.pump(const Duration(seconds: 5));
      await engine.syncBackgroundInbox();
      expect(texts(), ['早呀', '早呀！', '刚看到小猫']);
      expect(fixture.calls, hasLength(1));
    },
  );

  testWidgets('sticker sends preserve a first draft and archive vision frames', (
    tester,
  ) async {
    final root = Directory.systemTemp.createTempSync('luna_sticker_chat_');
    LunaChatStorage.storageDirOverride = root.path;
    addTearDown(() {
      LunaChatStorage.resetForTest();
      root.deleteSync(recursive: true);
    });
    final library = Directory.fromUri(root.uri.resolve('luna_stickers/'))
      ..createSync();
    const png =
        'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAACklEQVR4nGMAAQAABQABDQottAAAAABJRU5ErkJggg==';
    final original = File.fromUri(library.uri.resolve('one.png'))
      ..writeAsBytesSync(base64Decode(png));
    final preview = File.fromUri(library.uri.resolve('one.thumb.png'))
      ..writeAsBytesSync(base64Decode(png));
    final libraryMarker = File.fromUri(library.uri.resolve('unrelated.png'))
      ..writeAsStringSync('other');
    final sticker = StickerDto(
      stickerId: 'one',
      filePath: original.path,
      thumbPath: preview.path,
      mimeType: 'image/png',
      isAnimated: false,
      width: 1,
      height: 1,
      sha256: 'synthetic-hash',
      sortOrder: 0,
      createdAtMs: 0,
    );
    final fixture = _ChatFixture();
    final engine = LunaChatEngine(chatCompletion: fixture.complete);
    addTearDown(engine.dispose);
    final card = LunaRustBridge.activeCharacterCard.id;
    var entered = false;
    unawaited(engine.enterRoleChat(card).then((_) => entered = true));
    await pumpUntilIo(tester, () => entered);
    final initialScope = engine.composerScopeForCard(card);
    final draftPhoto = LunaPickedPhoto(
      path: libraryMarker.path,
      name: 'draft.png',
    );
    engine.composerDrafts.update(
      initialScope,
      text: 'Keep the draft',
      quoteId: null,
      photos: [draftPhoto],
    );

    for (var count = 1; count <= 5; count++) {
      unawaited(engine.sendSticker(card, sticker));
      await pumpUntilIo(
        tester,
        () => engine.visibleMessagesForCard(card).length == count,
      );
    }
    final sent = engine.visibleMessagesForCard(card);
    expect(engine.composerScopeForCard(card), initialScope);
    expect(engine.composerDrafts[initialScope]?.text, 'Keep the draft');
    expect(engine.composerDrafts[initialScope]?.photos, [draftPhoto]);
    expect(sent.map((m) => m.sticker?.filePath).toSet(), hasLength(1));
    expect(sent.first.sticker!.filePath, isNot(original.path));
    original.deleteSync();
    preview.deleteSync();

    await tester.pump(_mergeWindow);
    await pumpUntilIo(tester, () => fixture.calls.isNotEmpty);
    final user = fixture.calls.single.messages.last;
    expect(user.content, isEmpty);
    expect(user.images, isEmpty);
    final bubbles = user.bubbles!;
    expect(bubbles, hasLength(5));
    expect(bubbles.expand((b) => b.images), hasLength(5));
    expect(
      bubbles
          .expand((b) => b.images)
          .every(
            (image) =>
                image.mimeType == 'image/png' &&
                image.base64Data == png &&
                image.isSticker == true &&
                image.sourceMessageId != null,
          ),
      isTrue,
    );
    expect(
      bubbles.every(
        (b) =>
            b.text.isEmpty &&
            b.stickerCaption == '' &&
            b.kind == ChatBubbleKind.normal &&
            b.isCurrentTurn &&
            b.messageId != null,
      ),
      isTrue,
    );
    fixture.calls.single.result.complete(_reply(['收到表情包']));
    await _finishMotion(tester);
    expect(engine.visibleMessagesForCard(card).last.text, '收到表情包');
    await _flush(tester);
    final restored = await readWidgetPrivateHistory(tester);
    final restoredSticker =
        restored!.messagesByConversation.values.single.first.sticker!;
    expect(File(restoredSticker.filePath).existsSync(), isTrue);
    expect(File(restoredSticker.thumbPath).existsSync(), isTrue);

    var cleared = false;
    unawaited(engine.clearRoleChat(card).then((_) => cleared = true));
    await pumpUntilIo(tester, () => cleared);
    expect(File(restoredSticker.filePath).existsSync(), isFalse);
    expect(libraryMarker.existsSync(), isTrue);
  });
  for (final sustain in [false, true]) {
    testWidgets(
      'short followup budget, user reset and wrap up sustain=$sustain',
      (tester) async {
        final fixture = _ChatFixture();
        final engine = LunaChatEngine(chatCompletion: fixture.complete);
        addTearDown(engine.dispose);
        await tester.pump();
        final card = LunaRustBridge.activeCharacterCard.id;
        await engine.enterRoleChat(card);
        Future<void> tick(int delta) async {
          await tester.pump(Duration(milliseconds: delta));
          await tester.pump();
        }

        void send(String text) {
          expect(
            engine.sendMessage(
              cardId: card,
              scope: engine.composerScopeForCard(card),
              message: LunaOutgoingMessage(text: text, photos: const []),
              photos: const [],
              quoteId: null,
            ),
            isTrue,
          );
        }

        send('请往下说');
        await tick(2200);
        fixture.calls.single.result.complete(
          _reply(['一'], followupDelay: 3, sustain: sustain),
        );
        await tick(0);
        await tick(330);
        engine.updateMergeTyping('');
        await tick(1799);
        expect(fixture.calls.length, 1);
        await tick(1);
        final first = fixture.calls[1];
        expect(first.messages.map((m) => m.role), ['user', 'assistant']);
        expect(first.timeContext, isNull);
        expect(
          first.interactionContext.shortFollowup!.budgetSec,
          sustain ? 90 : 60,
        );
        expect(first.interactionContext.shortFollowup!.wrapUp, false);
        final budget = sustain ? 90 : 60;
        await tick((budget - 14) * 1000);
        // Returning another directive cannot restart the clock or change its tier.
        first.result.complete(
          _reply(['二'], followupDelay: 3, sustain: !sustain),
        );
        await tick(0);
        await tick(2340);
        final last = fixture.calls[2];
        expect(last.interactionContext.shortFollowup!.wrapUp, true);
        expect(last.interactionContext.shortFollowup!.sustain, sustain);
        expect(
          last.interactionContext.shortFollowup!.elapsedSec,
          greaterThan(budget - 15),
        );
        last.result.complete(_reply(['三'], followupDelay: 3, sustain: true));
        await tick(0);
        await tick(3000);
        await tick(6000);
        expect(fixture.calls.length, 3);
        expect(engine.visibleMessagesForCard(card).map((m) => m.text), [
          '请往下说',
          '一',
          '二',
          '三',
        ]);
        send('重新来');
        await tick(2200);
        fixture.calls.last.result.complete(_reply(['新'], followupDelay: 3));
        await tick(0);
        await tick(2150);
        expect(
          fixture.calls.last.interactionContext.shortFollowup!.elapsedSec,
          1,
        );
        fixture.calls.last.result.complete(_reply([], error: 'offline'));
        await tick(0);
        expect(
          engine
              .visibleMessagesForCard(card)
              .any((m) => m.replyState == LunaReplyState.failed),
          false,
        );
      },
    );
  }

  testWidgets(
    'decoupled followup API timeout allows slow wrap-up responses past 60s and logs timeout',
    (tester) async {
      await tester.runAsync(LunaDiagnostics.clear);
      addTearDown(LunaDiagnostics.clear);
      final fixture = _ChatFixture();
      final engine = LunaChatEngine(chatCompletion: fixture.complete);
      addTearDown(engine.dispose);
      await tester.pump();
      final card = LunaRustBridge.activeCharacterCard.id;
      await engine.enterRoleChat(card);
      Future<void> tick(int delta) async {
        await tester.pump(Duration(milliseconds: delta));
        await tester.pump();
      }

      expect(
        engine.sendMessage(
          cardId: card,
          scope: engine.composerScopeForCard(card),
          message: const LunaOutgoingMessage(text: '慢慢讲', photos: []),
          photos: const [],
          quoteId: null,
        ),
        isTrue,
      );
      await tick(2200);
      fixture.calls.single.result.complete(_reply(['开头'], followupDelay: 3));
      await tick(0);
      await tick(1500);
      engine.updateMergeTyping('');
      await tick(1800);
      expect(fixture.calls.length, 2);

      // Advance 50s while first followup arrives; remaining chain budget is 10s (< 15s -> wrapUp).
      await tick(50000);
      fixture.calls[1].result.complete(_reply(['中段'], followupDelay: 3));
      await tick(0);
      await tick(1500);
      await tick(2000);
      expect(fixture.calls.length, 3);
      final slowCall = fixture.calls[2];
      expect(slowCall.interactionContext.shortFollowup!.wrapUp, isTrue);

      // Slow thinking model takes 25s (past 60s chain deadline, well within 60s API budget).
      await tick(25000);
      slowCall.result.complete(_reply(['结尾总算到了']));
      await tick(0);
      await tick(2500);
      expect(engine.visibleMessagesForCard(card).map((m) => m.text), [
        '慢慢讲',
        '开头',
        '中段',
        '结尾总算到了',
      ]);
      expect(
        LunaDiagnostics.entries.value.where(
          (e) => e.event == LunaEvent.followupTriggered,
        ),
        hasLength(2),
      );
      expect(
        LunaDiagnostics.entries.value.where(
          (e) => e.event == LunaEvent.followupTimedOut,
        ),
        isEmpty,
      );

      // Now verify a truly hung followup times out after its dedicated 60s API budget.
      expect(
        engine.sendMessage(
          cardId: card,
          scope: engine.composerScopeForCard(card),
          message: const LunaOutgoingMessage(text: '第二段', photos: []),
          photos: const [],
          quoteId: null,
        ),
        isTrue,
      );
      await tick(2200);
      fixture.calls.last.result.complete(_reply(['起头'], followupDelay: 3));
      await tick(0);
      await tick(1500);
      engine.updateMergeTyping('');
      await tick(1800);
      expect(fixture.calls.length, 5);
      await tick(60000);
      expect(
        LunaDiagnostics.entries.value.where(
          (e) => e.event == LunaEvent.followupTimedOut,
        ),
        hasLength(1),
      );
    },
  );

  testWidgets(
    'typing grace, send interruption, page and lifecycle cancel followups',
    (tester) async {
      final fixture = _ChatFixture();
      final engine = LunaChatEngine(chatCompletion: fixture.complete);
      addTearDown(engine.dispose);
      await tester.pump();
      final card = LunaRustBridge.activeCharacterCard.id;
      await engine.enterRoleChat(card);
      Future<void> tick(int delta) async {
        await tester.pump(Duration(milliseconds: delta));
        await tester.pump();
      }

      void send(String text) => engine.sendMessage(
        cardId: card,
        scope: engine.composerScopeForCard(card),
        message: LunaOutgoingMessage(text: text, photos: const []),
        photos: const [],
        quoteId: null,
      );
      Future<void> mainReply() async {
        await tick(2200);
        fixture.calls.last.result.complete(_reply(['好'], followupDelay: 3));
        await tick(0);
        await tick(1000);
      }

      send('开始');
      await mainReply();
      for (var i = 0; i < 4; i++) {
        engine.updateMergeTyping('草稿$i');
        await tick(4000);
        expect(fixture.calls.length, 1);
      }
      await tick(1999);
      expect(fixture.calls.length, 1);
      await tick(1);
      expect(fixture.calls.length, 2);
      send('插话');
      fixture.calls[1].result.complete(_reply(['已丢弃']));
      await mainReply();
      expect(
        engine.visibleMessagesForCard(card).any((m) => m.text == '已丢弃'),
        false,
      );
      engine.updateMergeTyping('草稿');
      await tick(2300);
      expect(fixture.calls.length, 3);
      engine.updateMergeTyping('');
      await tick(0);
      expect(fixture.calls.length, 4);
      fixture.calls.last.result.complete(_reply(['静'], followupDelay: 3));
      await tick(0);
      await tick(1500);
      engine.leaveRoleChat(card);
      await engine.enterRoleChat(card);
      await tick(10000);
      expect(fixture.calls.length, 4);
      send('继续');
      await mainReply();
      engine.handleLifecycleState(AppLifecycleState.paused);
      engine.handleLifecycleState(AppLifecycleState.resumed);
      await tick(10000);
      expect(fixture.calls.length, 5);
    },
  );
  testWidgets(
    'an imminent followup bubble lands before the interjection; remaining drafts are discarded',
    (tester) async {
      final fixture = _ChatFixture();
      final chat = LunaChatEngine(chatCompletion: fixture.complete);
      addTearDown(chat.dispose);
      await tester.pump();
      final card = LunaRustBridge.activeCharacterCard.id;
      await chat.enterRoleChat(card);
      Future<void> tick(int d) async {
        await tester.pump(Duration(milliseconds: d));
        await tester.pump();
      }

      void send(String text) => chat.sendMessage(
        cardId: card,
        scope: chat.composerScopeForCard(card),
        message: LunaOutgoingMessage(text: text, photos: const []),
        photos: const [],
        quoteId: null,
      );
      send('数吧');
      await tick(2200);
      fixture.calls.single.result.complete(_reply(['一'], followupDelay: 3));
      await tick(0);
      await tick(1000);
      await tick(1800);
      fixture.calls.last.result.complete(
        _reply(['二', '未发出的三'], followupDelay: 3),
      );
      await tick(0);
      await tick(400);
      expect(chat.visibleMessagesForCard(card).map((m) => m.text), ['数吧', '一']);
      send('等一下');
      await tick(900);
      await tick(1400);
      final call = fixture.calls.last;
      expect(
        call.messages.map((m) => m.bubbles!.map((b) => b.text).join('\n')),
        ['数吧', '一\n二', '等一下'],
      );
      expect(call.interactionContext.shortFollowup, isNull);
      expect(call.systemPromptOverride, isNotNull);
      call.result.complete(_reply(['好']));
      await tick(0);
      await tick(3500);
      expect(chat.visibleMessagesForCard(card).map((m) => m.text), [
        '数吧',
        '一',
        '二',
        '等一下',
        '好',
      ]);
    },
  );

  test('long chat reads only its tail, preserves remote quotes and merges a concurrent send', () async {
    final dir = Directory.systemTemp.createTempSync('luna_pages_');
    LunaChatStorage.storageDirOverride = dir.path;
    addTearDown(() {
      LunaChatStorage.resetForTest();
      dir.deleteSync(recursive: true);
    });
    const id = 'chat_1';
    final card = LunaRustBridge.activeCharacterCard.id;
    const count = 1000;
    final history = [
      for (int i = 1; i <= count; i++)
        LunaChatMessage(
          id: 'msg_$i',
          sender: i.isOdd ? LunaMessageSender.user : LunaMessageSender.ai,
          text: '内容$i',
          sentAtMs: 1780000000000 + i,
          replyToMessageId: i == count ? 'msg_1' : null,
        ),
    ];
    await seedPrivateHistory(
      LunaChatHistorySnapshot(
        conversations: [
          LunaConversationSummary(id: id, title: '分页', characterCardId: card),
        ],
        messagesByConversation: {id: history},
        activeConversationId: id,
        conversationSeq: 1,
        messageSeq: count,
      ),
    );
    LunaChatStorage.resetForTest();
    LunaChatStorage.storageDirOverride = dir.path;
    final fixture = _ChatFixture();
    final engine = LunaChatEngine(chatCompletion: fixture.complete);
    addTearDown(engine.dispose);
    await engine.enterRoleChat(card);
    final db = privateChatFixture(dir.path);
    expect(db.pageReads, [id]);
    expect(
      engine.visibleMessagesForCard(card),
      hasLength(LunaPrivateChatStorage.pageSize),
    );
    expect(engine.quoteSourceFor(card, 'msg_1')?.text, '内容1');
    final gate = Completer<void>();
    db.beforePage = (_) => gate.future;
    final page = engine.loadEarlierMessages(id);
    final duplicate = engine.loadEarlierMessages(id);
    expect(
      engine.sendMessage(
        cardId: card,
        scope: engine.composerScopeForCard(card),
        message: const LunaOutgoingMessage(text: '继续', photos: []),
        photos: const [],
        quoteId: 'msg_1',
      ),
      isTrue,
    );
    await _waitFor(() => fixture.calls.isNotEmpty);
    expect(
      fixture.calls.single.messages.last.bubbles!.single.replyQuote!.text,
      '内容1',
    );
    expect(
      fixture
          .calls
          .single
          .messages
          .last
          .bubbles!
          .single
          .replyQuote!
          .targetMessageId,
      'msg_1',
    );
    expect(
      fixture.retainedStarts.single,
      greaterThanOrEqualTo(count - LunaPrivateChatStorage.pageSize),
    );
    gate.complete();
    await Future.wait([page, duplicate]);
    expect(db.pageReads, [id, id]);
    expect(
      engine.visibleMessagesForCard(card),
      hasLength(2 * LunaPrivateChatStorage.pageSize + 1),
    );
    fixture.calls.single.result.complete(_reply(['接着说']));
    await _waitFor(
      () => engine.visibleMessagesForCard(card).last.text == '接着说',
    );
    while (engine.hasEarlierMessages(id)) {
      await engine.loadEarlierMessages(id);
    }
    final messages = engine.visibleMessagesForCard(card);
    expect(messages.take(count).map((m) => m.id), history.map((m) => m.id));
    expect(messages.skip(count).map((m) => m.text), ['继续', '接着说']);
    expect(engine.quoteSourceFor(card, 'msg_1')?.text, '内容1');
    expect(await LunaChatStorage.flushPending(), isTrue);
    expect(db.messages[id]!.map((m) => m.id), messages.map((m) => m.id));
  });

  test(
    'a model window can extend behind the UI without including failed sends',
    () async {
      final dir = Directory.systemTemp.createTempSync('luna_window_');
      LunaChatStorage.storageDirOverride = dir.path;
      addTearDown(() {
        LunaChatStorage.resetForTest();
        dir.deleteSync(recursive: true);
      });
      const id = 'chat_1';
      final card = LunaRustBridge.activeCharacterCard.id;
      const count = 600;
      const boundary = count - LunaPrivateChatStorage.pageSize;
      final memory = _MemoryFixture(dir.path)..retainedStart = 300;
      final history = <LunaChatMessage>[];
      for (var i = 0; i < count; i++) {
        final failed = i == boundary || i == boundary - 1;
        final user = failed || i.isEven;
        final message = LunaChatMessage(
          id: 'msg_$i',
          sender: user ? LunaMessageSender.user : LunaMessageSender.ai,
          text: '内容$i',
          sentAtMs: 1780000000000 + i,
          voicePath: i == 301 || i == 302 ? 'voice_$i.wav' : null,
          replyGroupId: failed ? 'failed' : null,
          replyState: failed ? LunaReplyState.failed : null,
          replyToMessageId: i == 310 ? 'msg_1' : null,
        );
        history.add(message);
        memory.indexed.add(
          MemoryHistoryMessageDto(
            id: message.id,
            isUser: user,
            content: message.text,
            images: 0,
            recalled: false,
            sentAtMs: message.sentAtMs!,
            localDate: '',
          ),
        );
      }
      await seedPrivateHistory(
        LunaChatHistorySnapshot(
          conversations: [
            LunaConversationSummary(id: id, title: '跨页', characterCardId: card),
          ],
          messagesByConversation: {id: history},
          activeConversationId: id,
          conversationSeq: 1,
          messageSeq: count,
        ),
      );
      LunaChatStorage.resetForTest();
      LunaChatStorage.storageDirOverride = dir.path;
      addTearDown(LunaRustBridge.useMockMemoryApi(memory));
      final fixture = _ChatFixture();
      final engine = LunaChatEngine(chatCompletion: fixture.complete);
      addTearDown(engine.dispose);
      await engine.enterRoleChat(card);
      expect(engine.visibleMessagesForCard(card).first.id, 'msg_407');
      final db = privateChatFixture(dir.path);
      final reads = db.pageReads.length;
      expect(
        engine.sendMessage(
          quoteId: null,
          cardId: card,
          scope: engine.composerScopeForCard(card),
          message: const LunaOutgoingMessage(text: '还记得吗', photos: []),
          photos: const [],
        ),
        isTrue,
      );
      await _waitFor(() => fixture.calls.isNotEmpty);
      final sent = fixture.calls.single.messages;
      expect(sent.first.bubbles!.single.text, '内容300');
      expect(sent[1].bubbles!.single.text, '内容301');
      expect(sent[1].bubbles!.single.kind, ChatBubbleKind.voice);
      expect(sent[2].bubbles!.single.text, '内容302');
      expect(sent[2].bubbles!.single.kind, ChatBubbleKind.voice);
      expect(fixture.retainedStarts.single, 300);
      final singleQuote = sent
          .expand((m) => m.bubbles ?? const <ChatBubbleInput>[])
          .map((b) => b.replyQuote)
          .nonNulls
          .single;
      expect(singleQuote.text, '内容1');
      expect(singleQuote.targetMessageId, 'msg_1');
      expect(
        sent
            .expand((m) => m.bubbles ?? const <ChatBubbleInput>[])
            .map((b) => b.text)
            .join(' '),
        isNot(contains('内容407')),
      );
      expect(engine.visibleMessagesForCard(card).first.id, 'msg_407');
      expect(db.pageReads.length, reads + 1);
      fixture.calls.single.result.complete(
        _reply(['记得'], replyToMessageId: 'msg_310'),
      );
      await _waitFor(
        () => engine.visibleMessagesForCard(card).last.text == '记得',
      );
      expect(
        engine.visibleMessagesForCard(card).last.replyToMessageId,
        'msg_310',
      );
      expect(engine.earlierQuote(id, 'msg_310')?.text, '内容310');
      expect(await LunaChatStorage.flushPending(), isTrue);
    },
  );

  test(
    'a synchronized startup checkpoint only decodes its anchor block',
    () async {
      final storage = await Directory.systemTemp.createTemp(
        'luna_memory_cold_',
      );
      LunaChatStorage.storageDirOverride = storage.path;
      addTearDown(() async {
        LunaChatStorage.resetForTest();
        await storage.delete(recursive: true);
      });
      final cardId = LunaRustBridge.activeCharacterCard.id;
      final savedMessages = [
        for (var i = 1; i <= 320; i++)
          LunaChatMessage(
            id: 'msg_$i',
            sender: i == 2 ? LunaMessageSender.user : LunaMessageSender.ai,
            sentAtMs: 1780000000000 + i,
            sentAtOffsetMinutes: 0,
            replyTurnId: const {2, 64, 65}.contains(i) ? 'pending' : null,
            replyState: i == 2 ? LunaReplyState.pending : null,
          ),
      ];
      expect(
        await seedPrivateHistory(
          LunaChatHistorySnapshot(
            conversations: [
              LunaConversationSummary(
                id: 'chat_1',
                title: 'History',
                characterCardId: cardId,
              ),
            ],
            messagesByConversation: {'chat_1': savedMessages},
            activeConversationId: 'chat_1',
            conversationSeq: 1,
            messageSeq: 320,
          ),
        ),
        isTrue,
      );
      LunaChatStorage.resetForTest();
      LunaChatStorage.storageDirOverride = storage.path;
      final memory = _MemoryFixture(storage.path, restoredPendingUsers: true);
      memory.indexed.addAll([
        for (final message in savedMessages)
          if (message.isUser || message.replyTurnId == null)
            MemoryHistoryMessageDto(
              id: message.id,
              isUser: message.isUser,
              content: '',
              images: 0,
              recalled: false,
              sentAtMs: message.sentAtMs!,
              localDate: '',
            ),
      ]);
      addTearDown(LunaRustBridge.useMockMemoryApi(memory));
      final chat = LunaChatEngine();
      addTearDown(chat.dispose);
      await memory.firstCheckpointRead.future;
      await Future<void>.delayed(Duration.zero);
      expect(chat.historyHydrated, isTrue);
      expect(privateChatFixture(storage.path).pageReads, ['chat_1']);
      expect(memory.syncs, isEmpty);
      expect(memory.indexed, hasLength(318));
      expect(memory.indexed.last.id, 'msg_320');

      memory.indexed.removeLast();
      memory.timedCount = 315;
      await LunaRustBridge.syncHistoryBeforeMemoryRefresh!(cardId);
      final increment = memory.syncs.single;
      expect(increment.reset, isFalse);
      expect(increment.expectedTimedCount, 315);
      expect(increment.localMinutes, hasLength(2));
      expect(increment.localMinutes, everyElement(isNotNull));
      expect(increment.messages.map((message) => message.id), ['msg_320']);
      expect(privateChatFixture(storage.path).pageReads, ['chat_1', 'chat_1']);

      memory.indexed.removeLast();
      memory.indexed.add(memory.indexed.first);
      await LunaRustBridge.syncHistoryBeforeMemoryRefresh!(cardId);
      expect(memory.syncs[1].reset, isTrue);
      expect(memory.indexed, hasLength(318));
      expect(memory.indexed[1].id, 'msg_2');
      expect(memory.indexed.last.id, 'msg_320');
    },
  );

  test(
    'a recalled prefix is repaired without resetting an unchanged tail anchor',
    () async {
      final storage = await Directory.systemTemp.createTemp(
        'luna_retracted_prefix_',
      );
      LunaChatStorage.storageDirOverride = storage.path;
      addTearDown(() async {
        LunaChatStorage.resetForTest();
        await storage.delete(recursive: true);
      });
      final card = LunaRustBridge.activeCharacterCard.id;
      final history = [
        const LunaChatMessage(
          id: 'draft',
          sender: LunaMessageSender.ai,
          recall: (text: '旧台词', atMs: 10),
          sentAtMs: 1,
        ),
        for (int i = 0; i < 210; i++)
          LunaChatMessage(
            id: 'm_$i',
            sender: LunaMessageSender.ai,
            text: '消息$i',
            sentAtMs: i + 2,
          ),
        const LunaChatMessage(
          id: 'tail',
          sender: LunaMessageSender.ai,
          text: '改口',
          sentAtMs: 212,
        ),
      ];
      await seedPrivateHistory(
        LunaChatHistorySnapshot(
          conversations: [
            LunaConversationSummary(
              id: 'chat_1',
              title: 'chat',
              characterCardId: card,
            ),
          ],
          messagesByConversation: {'chat_1': history},
          activeConversationId: 'chat_1',
          conversationSeq: 1,
          messageSeq: history.length,
        ),
      );
      LunaChatStorage.resetForTest();
      LunaChatStorage.storageDirOverride = storage.path;
      final api = _MemoryFixture(storage.path);
      for (final m in history) {
        api.indexed.add(
          MemoryHistoryMessageDto(
            id: m.id,
            isUser: false,
            content: m.text,
            images: 0,
            recalled: false,
            sentAtMs: m.sentAtMs!,
            localDate: '',
          ),
        );
      }
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      final engine = LunaChatEngine();
      addTearDown(engine.dispose);
      await api.firstCheckpointRead.future;
      await LunaRustBridge.syncHistoryBeforeMemoryRefresh!(card);
      expect(api.retractions, [
        ['draft'],
      ]);
      expect(api.syncs, isEmpty);
      expect(api.indexed.first.recalled, isTrue);
    },
  );

  testWidgets(
    'switching chats lets observers finish and flushes the old tail',
    (tester) async {
      final storage = Directory.systemTemp.createTempSync(
        'luna_memory_switch_',
      );
      LunaChatStorage.storageDirOverride = storage.path;
      addTearDown(() {
        LunaChatStorage.resetForTest();
        storage.deleteSync(recursive: true);
      });
      final original = LunaRustBridge.providerConfig.value;
      LunaRustBridge.providerConfig.value = const ProviderConfigDto(
        protocol: ApiProtocol.openAiCompatible,
        baseUrl: 'http://127.0.0.1:8080/v1',
        primaryModel: 'fixture',
        models: [],
        hasApiKey: false,
        apiKeyPreview: '',
        contextLength: 262144,
        contextThreshold: 209715,
        reasoningEffort: ReasoningEffort.off,
      );
      addTearDown(() => LunaRustBridge.providerConfig.value = original);
      _withTwoRoles('other_role', '另一个角色');
      final saved = await tester.runAsync(
        () => seedPrivateHistory(
          const LunaChatHistorySnapshot(
            conversations: [
              LunaConversationSummary(
                id: 'old',
                title: 'previous conversation',
                characterCardId: 'luna_default',
              ),
              LunaConversationSummary(
                id: 'next',
                title: 'other conversation',
                characterCardId: 'other_role',
              ),
            ],
            messagesByConversation: {
              'old': [
                LunaChatMessage(
                  id: 'msg_1',
                  sender: LunaMessageSender.user,
                  text: 'The previous conversation is still being observed.',
                ),
              ],
              'next': [
                LunaChatMessage(
                  id: 'msg_2',
                  sender: LunaMessageSender.user,
                  text: 'Other conversation message',
                ),
              ],
            },
            activeConversationId: 'old',
            conversationSeq: 2,
            messageSeq: 2,
          ),
        ),
      );
      expect(saved, isTrue);
      final memory = _MemoryFixture(storage.path);
      addTearDown(LunaRustBridge.useMockMemoryApi(memory));
      await _mount(tester, _ChatFixture(), cardId: 'luna_default');
      await pumpUntilIo(tester, () => memory.observers.length == 1);
      final first = memory.observerCalls.single;
      expect(first.flushTail, isFalse);
      await _switchToRole(tester, 'other_role');
      expect(_feedMessages(tester).single.text, 'Other conversation message');
      expect(memory.cancelled.contains(first.request), isFalse);
      const completed = MemoryMaintenanceDto(
        committed: true,
        hasMore: false,
        reflectionDue: false,
      );
      memory.observers.first.complete(completed);
      await pumpUntilIo(tester, () => memory.observers.length == 2);
      final continuation = memory.observerCalls.last;
      expect(continuation.conversation, 'old');
      expect(continuation.flushTail, isTrue);
      memory.observers.last.complete(completed);
      await pumpUntilIo(
        tester,
        () => memory.cancelled.contains(continuation.request),
      );
      await tester.pumpWidget(const SizedBox.shrink());
      await readDurableDrafts(tester);
    },
  );

  testWidgets(
    'memory batches reuse the index until persisted history changes',
    (tester) async {
      final storage = Directory.systemTemp.createTempSync(
        'luna_memory_batches_',
      );
      LunaChatStorage.storageDirOverride = storage.path;
      addTearDown(() {
        LunaChatStorage.resetForTest();
        storage.deleteSync(recursive: true);
      });
      const conversationId = 'conv_1';
      final saved = await tester.runAsync(
        () => seedPrivateHistory(
          const LunaChatHistorySnapshot(
            conversations: [
              LunaConversationSummary(
                id: conversationId,
                title: 'persisted conversation',
                characterCardId: 'luna_default',
              ),
            ],
            messagesByConversation: {
              conversationId: [
                LunaChatMessage(
                  id: 'msg_1',
                  sender: LunaMessageSender.user,
                  text: 'First turn',
                ),
              ],
            },
            activeConversationId: conversationId,
            conversationSeq: 1,
            messageSeq: 1,
          ),
        ),
      );
      expect(saved, isTrue);
      final original = LunaRustBridge.providerConfig.value;
      LunaRustBridge.providerConfig.value = const ProviderConfigDto(
        protocol: ApiProtocol.openAiCompatible,
        baseUrl: 'http://127.0.0.1:8080/v1',
        primaryModel: 'fixture',
        models: [],
        hasApiKey: false,
        apiKeyPreview: '',
        contextLength: 262144,
        contextThreshold: 209715,
        reasoningEffort: ReasoningEffort.off,
      );
      addTearDown(() => LunaRustBridge.providerConfig.value = original);
      final memory = _MemoryFixture(storage.path);
      addTearDown(LunaRustBridge.useMockMemoryApi(memory));
      final chat = _ChatFixture();
      await _mount(tester, chat);
      await pumpUntilIo(tester, () => memory.observers.length == 1);
      expect(memory.checkpointReads, 1);
      expect(memory.indexed.map((message) => message.id), ['msg_1']);

      const more = MemoryMaintenanceDto(
        committed: true,
        hasMore: true,
        reflectionDue: false,
      );
      memory.observers[0].complete(more);
      await pumpUntilIo(tester, () => memory.observers.length == 2);
      expect(memory.checkpointReads, 1);

      await _send(tester, 'Follow-up turn');
      await pumpUntilIo(tester, () => chat.calls.isNotEmpty);
      chat.calls.single.result.complete(_reply([], silentCompletion: true));
      await pumpUntilIo(
        tester,
        () => _feedMessages(tester).last.replyTurnId == null,
      );
      // Prompt preparation also reads the checkpoint while the observer waits.
      final readsBeforeContinuation = memory.checkpointReads;
      expect(readsBeforeContinuation, 2);
      memory.observers[1].complete(more);
      await pumpUntilIo(tester, () => memory.observers.length == 3);
      expect(memory.checkpointReads, readsBeforeContinuation + 1);
      expect(memory.indexed.map((message) => message.id), ['msg_1', 'msg_2']);

      final cancellations = memory.cancelledRequests;
      memory.observers[2].complete(
        const MemoryMaintenanceDto(
          committed: true,
          hasMore: false,
          reflectionDue: false,
        ),
      );
      await pumpUntilIo(tester, () => memory.cancelledRequests > cancellations);
      await tester.pumpWidget(const SizedBox.shrink());
      await readDurableDrafts(tester);
      expect(memory.observers, hasLength(3));
    },
  );

  testWidgets(
    'perspective snapshot is a reversed local view, not a copied attachment',
    (tester) async {
      final storage = Directory.systemTemp.createTempSync('luna_snapshot_');
      LunaChatStorage.storageDirOverride = storage.path;
      addTearDown(() {
        LunaChatStorage.resetForTest();
        storage.deleteSync(recursive: true);
      });
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '一起去看海吗');
      await pumpUntilIo(tester, () => fixture.calls.length == 1);
      fixture.calls.single.result.complete(_reply(['走啊']));
      await _finishMotion(tester);
      await _send(tester, '截图为证');
      await pumpUntilIo(tester, () => fixture.calls.length == 2);
      fixture.calls.last.result.complete(_reply(['留着呢'], snapshot: true));
      await _finishMotion(tester);
      final rows = _feedMessages(tester);
      expect(rows, hasLength(4));
      expect(rows.last.snapshotIds, [rows[0].id, rows[1].id]);
      expect(rows.last.photos, isEmpty);
      final tile = find.byKey(ValueKey('snapshot-${rows.last.id}'));
      final mine = find.descendant(of: tile, matching: find.text('一起去看海吗'));
      final theirs = find.descendant(of: tile, matching: find.text('走啊'));
      expect(tester.getCenter(mine).dx, lessThan(tester.getCenter(theirs).dx));
      await _flush(tester);
      expect(
        privateChatFixture(storage.path)
            .messages
            .values
            .single
            .last
            .snapshotIds,
        rows.last.snapshotIds,
      );
      await tester.pumpWidget(const SizedBox.shrink());
      await readDurableDrafts(tester);
    },
  );

  test('snapshot references fail closed on recall, missing pages or hidden sources', () {
    const user = LunaChatMessage(
      id: 'u',
      sender: LunaMessageSender.user,
      text: '今晚',
    );
    const ai = LunaChatMessage(
      id: 'a',
      sender: LunaMessageSender.ai,
      text: '好',
    );
    const ask = LunaChatMessage(
      id: 'q',
      sender: LunaMessageSender.user,
      text: '截图',
    );
    const shot = LunaChatMessage(
      id: 's',
      sender: LunaMessageSender.ai,
      text: '看',
      snapshotIds: ['u', 'a'],
    );
    const positions = {'u': 0, 'a': 1, 'q': 2, 's': 3};
    expect(
      shot.snapshotRows([ai, ask, shot], {'a': 0, 'q': 1, 's': 2}, 2),
      isEmpty,
    );
    for (final changed in [
      ai.copyWith(recall: (text: '撤回', atMs: 3)),
      ai.copyWith(replyDeferred: true),
      const LunaChatMessage(
        id: 'a',
        sender: LunaMessageSender.ai,
        text: '通话',
        callId: 'call_1',
      ),
      const LunaChatMessage(
        id: 'a',
        sender: LunaMessageSender.ai,
        text: '语音',
        voicePath: 'audio',
      ),
      const LunaChatMessage(
        id: 'a',
        sender: LunaMessageSender.ai,
        text: '事件',
        isSystemEvent: true,
      ),
    ]) {
      final rows = [user, changed, ask, shot];
      expect(LunaChatMessage.snapshotBefore(rows, 2), isNull);
      expect(shot.snapshotRows(rows, positions, 3), isEmpty);
    }
  });

  testWidgets('stores the visible reply delivered by the Rust contract', (
    tester,
  ) async {
    final storage = Directory.systemTemp.createTempSync('luna_timeline_echo_');
    LunaChatStorage.storageDirOverride = storage.path;
    addTearDown(() {
      LunaChatStorage.resetForTest();
      storage.deleteSync(recursive: true);
    });
    final fixture = _ChatFixture();
    await _mount(tester, fixture);
    await _send(tester, '聊点别的吧');
    await pumpUntilIo(tester, () => fixture.calls.isNotEmpty);
    fixture.calls.single.result.complete(_reply(['那说说近况吧']));
    await _finishMotion(tester);
    expect(_feedMessages(tester).map((message) => message.text), [
      '聊点别的吧',
      '那说说近况吧',
    ]);
    await _flush(tester);
    final history = privateChatFixture(storage.path).messages.values.single
        .map((message) => message.text)
        .join('\n');
    expect(history, isNot(contains('CHAT_TIME')));
    expect(history, isNot(contains('time_gap')));
    expect(history, contains('那说说近况吧'));
    await tester.pumpWidget(const SizedBox.shrink());
    await readDurableDrafts(tester);
  });

  test(
    'HTTP 200 upstream completion failures retain their diagnostic reason',
    () {
      expect(
        LunaDiagnostics.chatFailureFor(200, '模型返回内容为空'),
        LunaEvent.chatEmptyReply,
      );
      expect(
        LunaDiagnostics.chatFailureFor(200, '上游回复达到长度限制'),
        LunaEvent.chatReplyTruncated,
      );
      expect(
        LunaDiagnostics.chatFailureFor(200, '上游回复被内容过滤'),
        LunaEvent.chatReplyFiltered,
      );
      expect(
        LunaDiagnostics.chatFailureFor(200, '上游对话服务返回错误'),
        LunaEvent.chatInvalidResponse,
      );
    },
  );

  testWidgets('failure isolation, old-turn retry and duplicate tap guard', (
    tester,
  ) async {
    final fixture = _ChatFixture();
    await _mount(tester, fixture);
    await _send(tester, '较早的用户消息');
    expect(fixture.calls, hasLength(1));
    final firstTime = fixture.calls[0].timeContext!;
    expect(firstTime.isFirstTurn, isTrue);
    expect(firstTime.previousMessageAt, isNull);
    expect(firstTime.currentUserText, '较早的用户消息');

    fixture.calls[0].result.complete(
      _reply(
        ['不可显示的上游半截或错误响应'],
        status: 429,
        error: 'provider response with private fixture marker',
      ),
    );
    await tester.pumpAndSettle(const Duration(milliseconds: 16));
    expect(_retry('msg_1'), findsOneWidget);
    expect(_retry('msg_2'), findsNothing);
    expect(find.text('不可显示的上游半截或错误响应'), findsNothing);
    expect(find.textContaining('private fixture marker'), findsNothing);
    await _send(tester, '随后发送的用户消息');
    expect(fixture.calls, hasLength(2));
    expect(
      fixture.calls[1].messages.single.bubbles!.single.text,
      '随后发送的用户消息',
    );
    final secondTime = fixture.calls[1].timeContext!;
    expect(secondTime.isFirstTurn, isFalse);
    expect(secondTime.previousMessageAt, firstTime.currentMessageAt);
    expect(secondTime.currentUserText, '随后发送的用户消息');

    fixture.calls[1].result.complete(_reply(['第二轮已回复']));
    await _finishMotion(tester);
    expect(find.bySemanticsLabel('重试回复'), findsOneWidget);
    final staleTap = tester.widget<IconButton>(_retry('msg_1')).onPressed!;
    await tester.tap(_retry('msg_1'));
    staleTap();
    await tester.pump();
    expect(fixture.calls, hasLength(3));
    expect(
      fixture.calls[2].messages.single.bubbles!.single.text,
      '较早的用户消息',
    );
    expect(fixture.calls[2].timeContext, firstTime);
    expect(_retry('msg_1'), findsNothing);
    expect(find.text('较早的用户消息'), findsOneWidget);
    fixture.calls[2].result.completeError(
      TimeoutException('private timeout marker'),
    );
    await _finishMotion(tester);
    expect(_retry('msg_1'), findsOneWidget);
    expect(find.textContaining('private timeout marker'), findsNothing);
    expect(find.text('第二轮已回复'), findsOneWidget);
    await tester.tap(_retry('msg_1'));
    await tester.pump();
    fixture.calls[3].result.complete(_reply([], error: '上游流式回复不完整'));
    await _finishMotion(tester);
    expect(_retry('msg_1'), findsOneWidget);
    expect(find.textContaining('上游流式回复'), findsNothing);
    expect(
      LunaDiagnostics.entries.value.map((entry) => entry.event),
      containsAll([
        LunaEvent.chatRateLimited,
        LunaEvent.chatTimedOut,
        LunaEvent.chatStreamFailed,
      ]),
    );
  });

  testWidgets(
    'interruption supersedes a pending request through the merge window',
    (tester) async {
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '先说这句');
      await tester.pump(const Duration(milliseconds: 500));
      await tester.pump(const Duration(milliseconds: 500));
      expect(fixture.calls, hasLength(1));
      expect(_pillStatus(tester), LunaTopPillStatus.typing);

      await _send(tester, '还想补一句', waitForMerge: false);
      expect(fixture.calls, hasLength(1));
      expect(_pillStatus(tester), LunaTopPillStatus.idle);
      expect(_feedMessages(tester).map((message) => message.replyTurnId), [
        'msg_2',
        'msg_2',
      ]);
      expect(
        _feedMessages(tester)
            .every((message) => message.replyState == LunaReplyState.pending),
        isTrue,
      );

      // A late result during the new merge window is already stale.
      fixture.calls.single.result.complete(
        _reply(
          ['旧回复不应出现'],
          reactionEmoji: '🌙',
          recallDirective: const RecallDirectiveDto(
            draft: '旧撤回计划',
            precedingSegments: 0,
          ),
        ),
      );
      await tester.pump(const Duration(milliseconds: 2199));
      expect(fixture.calls, hasLength(1));
      expect(_pillStatus(tester), LunaTopPillStatus.typing);
      expect(
        _feedMessages(tester)
            .every((message) => message.isUser && !message.hasReaction),
        isTrue,
      );

      await tester.pump(const Duration(milliseconds: 1));
      expect(fixture.calls, hasLength(2));
      final replacement = fixture.calls.last;
      final mergedBubbles = replacement.messages.single.bubbles!;
      expect(mergedBubbles.map((b) => b.text), ['先说这句', '还想补一句']);
      expect(mergedBubbles.map((b) => b.messageId), ['msg_1', 'msg_2']);
      expect(
        mergedBubbles.every((b) => b.isCurrentTurn && b.batchId == 'msg_2'),
        isTrue,
      );
      expect(
        mergedBubbles.map(
          (b) => DateTime.parse(b.sentAt!).millisecondsSinceEpoch,
        ),
        _feedMessages(tester).map((message) => message.sentAtMs),
      );
      expect(
        replacement.timeContext!.currentMessageAt,
        mergedBubbles.first.sentAt,
      );
      expect(replacement.timeContext!.currentUserText, '先说这句\n还想补一句');
      expect(replacement.timeContext!.isFirstTurn, isTrue);
      expect(_pillStatus(tester), LunaTopPillStatus.typing);
      replacement.result.complete(_reply(['合并后的回复']));
      await _finishMotion(tester);

      expect(_feedMessages(tester).map((message) => message.text), [
        '先说这句',
        '还想补一句',
        '合并后的回复',
      ]);
      expect(
        _feedMessages(tester).every(
          (message) =>
              message.replyTurnId == null &&
              message.replyState == null &&
              !message.hasReaction,
        ),
        isTrue,
      );
      expect(_pillStatus(tester), LunaTopPillStatus.idle);
    },
  );

  testWidgets(
    'replacing a staged reply drops its draft and reaction and keeps one durable retry',
    (tester) async {
      final storage = Directory.systemTemp.createTempSync(
        'luna_chat_interrupt_',
      );
      LunaChatStorage.storageDirOverride = storage.path;
      addTearDown(() {
        LunaChatStorage.resetForTest();
        storage.deleteSync(recursive: true);
      });
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '旧轮的用户消息');
      fixture.calls.single.result.complete(
        _reply(
          ['旧轮待发的正文'],
          reactionEmoji: '🌙',
          recallDirective: const RecallDirectiveDto(
            draft: '旧轮待撤回的原句',
            precedingSegments: 0,
          ),
        ),
      );
      await tester.pump();
      await _flush(tester);
      final staged = (await readWidgetPrivateHistory(tester))!
          .messagesByConversation
          .values
          .single;
      expect(staged.where((message) => !message.isUser), hasLength(2));
      expect(
        staged
            .where((message) => !message.isUser)
            .every((message) => message.replyDeferred),
        isTrue,
      );
      expect(staged.first.hasReaction, isFalse);
      expect(_feedMessages(tester).single.isUser, isTrue);

      await _send(tester, '正文前的插话');
      expect(fixture.calls, hasLength(2));
      expect(
        fixture.calls.last.messages.single.bubbles!.map((b) => b.text),
        ['旧轮的用户消息', '正文前的插话'],
      );
      fixture.calls.last.result.complete(
        _reply([], status: 429, error: 'rate limited'),
      );
      await _finishMotion(tester);
      final failed = _feedMessages(tester);
      expect(failed.map((message) => message.failedReplyGroupId), [
        'msg_4',
        'msg_4',
      ]);
      expect(
        failed.every(
          (message) => message.replyTurnId == null && !message.hasReaction,
        ),
        isTrue,
      );
      expect(_retry('msg_1'), findsNothing);
      expect(_retry('msg_4'), findsOneWidget);
      await _flush(tester);
      await tester.pumpWidget(const SizedBox.shrink());
      await _mount(tester, fixture);
      expect(_feedMessages(tester), hasLength(2));
      expect(
        _feedMessages(tester).map((message) => message.failedReplyGroupId),
        ['msg_4', 'msg_4'],
      );
      await tester.tap(_retry('msg_4'));
      await pumpUntilIo(tester, () => fixture.calls.length == 3);
      expect(_feedMessages(tester).map((message) => message.replyState), [
        LunaReplyState.pending,
        LunaReplyState.pending,
      ]);
      expect(fixture.calls, hasLength(3));
      expect(
        fixture.calls.last.messages.single.bubbles!.map((b) => b.text),
        ['旧轮的用户消息', '正文前的插话'],
      );
      fixture.calls.last.result.complete(_reply(['重试成功'], reactionEmoji: '👍'));
      await _finishMotion(tester);
      expect(_feedMessages(tester).map((message) => message.text), [
        '旧轮的用户消息',
        '正文前的插话',
        '重试成功',
      ]);
      expect(
        _feedMessages(tester).every(
          (message) =>
              message.replyTurnId == null && message.replyState == null,
        ),
        isTrue,
      );
      expect(_feedMessages(tester)[1].reactionEmoji, '👍');
      await _flush(tester);
    },
  );

  for (final restart in [false, true]) {
    testWidgets(
      'cuts a visible reply and merges interjections after restart=$restart',
      (tester) async {
        final storage = Directory.systemTemp.createTempSync('luna_chat_cut_');
        LunaChatStorage.storageDirOverride = storage.path;
        addTearDown(() {
          LunaChatStorage.resetForTest();
          storage.deleteSync(recursive: true);
        });
        final fixture = _ChatFixture();
        await _mount(tester, fixture);
        await _send(tester, '先说一件事');
        expect(fixture.calls.single.systemPromptOverride, isNull);
        fixture.calls.single.result.complete(
          _reply(['收到', '接着把这一条回复说完' * 4, '还剩最后一句']),
        );
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 1200));
        expect(_feedMessages(tester).last.text, '收到');
        await _flush(tester);
        if (restart) {
          await tester.pumpWidget(const SizedBox.shrink());
          await _mount(tester, fixture, settleAfterOpen: false);
        }

        await _send(tester, '我想问周六的事', waitForMerge: false);
        await _flush(tester);
        final cut = (await readWidgetPrivateHistory(tester))!
            .messagesByConversation
            .values
            .single;
        expect(cut.map((message) => message.text), ['先说一件事', '收到', '我想问周六的事']);
        expect(cut.take(2).map((message) => message.replyTurnId), [null, null]);
        expect(cut.take(2).map((message) => message.replyGroupId), [
          'msg_1',
          'msg_1',
        ]);
        expect(cut.last.interjectedDuringReplyId, 'msg_1');
        expect(cut.any((message) => message.replyDeferred), isFalse);

        await _send(tester, '下午可以吗');
        await pumpUntilIo(tester, () => fixture.calls.length == 2);
        final queued = fixture.calls.last;
        expect(queued.messages.map((turn) => turn.role), [
          'user',
          'assistant',
          'user',
        ]);
        expect(
          queued.messages.map(
            (turn) => turn.bubbles!.map((b) => b.text).join('\n'),
          ),
          ['先说一件事', '收到', '我想问周六的事\n下午可以吗'],
        );
        expect(queued.systemPromptOverride, contains('实际发出'));
        queued.result.complete(_reply(['一起回答完了']));
        await _finishMotion(tester);
        expect(
          _feedMessages(tester)
              .where((message) => !message.isUser)
              .map((message) => message.text),
          ['收到', '一起回答完了'],
        );
        expect(
          _feedMessages(tester).every((message) => message.replyTurnId == null),
          isTrue,
        );

        await _send(tester, '好啊');
        await pumpUntilIo(tester, () => fixture.calls.length == 3);
        expect(fixture.calls.last.systemPromptOverride, isNull);
        fixture.calls.last.result.complete(_reply(['好啊']));
        await _finishMotion(tester);
        await _flush(tester);
        await tester.pumpWidget(const SizedBox.shrink());
        await readDurableDrafts(tester);
      },
    );
  }

  testWidgets(
    'only the imminent bubble lands and its context survives failure and restart',
    (tester) async {
      final storage = Directory.systemTemp.createTempSync('luna_chat_queue_');
      LunaChatStorage.storageDirOverride = storage.path;
      addTearDown(() {
        LunaChatStorage.resetForTest();
        storage.deleteSync(recursive: true);
      });
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '前一个问题');
      fixture.calls.single.result.complete(
        _reply(['好', '前一个问题的补充', '未发出的另一条补充']),
      );
      await tester.pump();
      await _flush(tester);
      final planned = (await readWidgetPrivateHistory(tester))!
          .messagesByConversation
          .values
          .single;
      final due = planned[2].deliveryTiming!.deliverAtMs.toInt();
      await tester.pump(
        Duration(milliseconds: due - clock.now().millisecondsSinceEpoch - 900),
      );
      expect(_feedMessages(tester).last.text, '好');

      await _send(tester, '那周六呢', waitForMerge: false);
      await _flush(tester);
      final trimmed = (await readWidgetPrivateHistory(tester))!
          .messagesByConversation
          .values
          .single;
      expect(trimmed.map((message) => message.text), [
        '前一个问题',
        '好',
        '前一个问题的补充',
        '那周六呢',
      ]);
      expect(
        trimmed.where((message) => message.replyDeferred).single.id,
        planned[2].id,
      );
      await tester.pump(const Duration(milliseconds: 899));
      expect(find.text('前一个问题的补充'), findsNothing);
      await tester.pump(const Duration(milliseconds: 1));
      expect(find.text('前一个问题的补充'), findsOneWidget);
      expect(fixture.calls, hasLength(1));

      await tester.pump(const Duration(milliseconds: 1300));
      await pumpUntilIo(tester, () => fixture.calls.length == 2);
      final context = fixture.calls.last.systemPromptOverride;
      expect(context, contains('实际发出'));
      expect(
        fixture.calls.last.messages.map(
          (turn) => turn.bubbles!.map((b) => b.text).join('\n'),
        ),
        ['前一个问题', '好\n前一个问题的补充', '那周六呢'],
      );
      fixture.calls.last.result.complete(_reply([], status: 429));
      await _finishMotion(tester);
      final retryId = _feedMessages(tester)
          .singleWhere((message) => message.text == '那周六呢')
          .id;
      await _flush(tester);
      await tester.pumpWidget(const SizedBox.shrink());
      await _mount(tester, fixture);

      expect(_feedMessages(tester).map((message) => message.text), [
        '前一个问题',
        '好',
        '前一个问题的补充',
        '那周六呢',
      ]);
      await tester.tap(_retry(retryId));
      await pumpUntilIo(tester, () => fixture.calls.length == 3);
      expect(fixture.calls.last.systemPromptOverride, context);
      expect(
        fixture.calls.last.messages[1].bubbles!.map((b) => b.text),
        ['好', '前一个问题的补充'],
      );
      fixture.calls.last.result.complete(_reply(['周六见']));
      await _finishMotion(tester);
      expect(
        _feedMessages(tester)
            .every((message) => message.interjectedDuringReplyId == null),
        isTrue,
      );

      await tester.pumpWidget(const SizedBox.shrink());
      await _flush(tester);
      await readDurableDrafts(tester);
    },
  );

  testWidgets(
    'uses the primary reply rhythm and keeps metadata out of history',
    (tester) async {
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '你想说什么');
      const text = '很想认真和你说';
      fixture.calls.single.result.complete(
        _reply([text], typingRhythm: ReplyTypingRhythm.singlePause),
      );
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 3500));
      expect(find.text(text), findsNothing);
      expect(find.textContaining('PACE:'), findsNothing);
      await _finishMotion(tester);
      expect(find.text(text), findsOneWidget);

      await _send(tester, '我听着');
      expect(
        fixture.calls.last.messages
            .where((turn) => turn.role == 'assistant')
            .single
            .bubbles!
            .single
            .text,
        text,
      );
      fixture.calls.last.result.complete(_reply(['好']));
      await _finishMotion(tester);
    },
  );

  testWidgets(
    'accepts a standalone reaction and still rejects an empty reply',
    (tester) async {
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '晚安，只贴一个月亮吧');
      fixture.calls.single.result.complete(_reply([], reactionEmoji: '🌙'));
      await _finishMotion(tester);
      expect(
        find.byKey(LunaChatFeed.reactionBadgeKey('msg_1')),
        findsOneWidget,
      );
      expect(_retry('msg_1'), findsNothing);
      final messages = tester
          .widget<LunaChatFeed>(find.byType(LunaChatFeed))
          .messages;
      expect(messages.single.reactionEmoji, '🌙');

      await _send(tester, '现在想听你说句话');
      fixture.calls.last.result.complete(_reply([]));
      await _finishMotion(tester);
      expect(_retry('msg_2'), findsOneWidget);
    },
  );

  testWidgets('backgrounding keeps an active provider request', (tester) async {
    final fixture = _ChatFixture();
    await _mount(tester, fixture);
    await _send(tester, '切后台之前的消息');
    await _lifecycle(tester, AppLifecycleState.paused);
    fixture.calls.single.result.complete(_reply(['接上了']));
    await tester.pump();
    await _lifecycle(tester, AppLifecycleState.resumed);
    await _finishMotion(tester);

    expect(fixture.calls, hasLength(1));
    expect(_retry('msg_1'), findsNothing);
    expect(find.text('切后台之前的消息'), findsOneWidget);
    expect(find.text('接上了'), findsOneWidget);
    await tester.pumpWidget(const SizedBox.shrink());
  });

  testWidgets('a reply keeps running on the list and marks the chat unread', (
    tester,
  ) async {
    final storage = Directory.systemTemp.createTempSync('luna_unread_reply_');
    LunaChatStorage.storageDirOverride = storage.path;
    addTearDown(() {
      LunaChatStorage.resetForTest();
      storage.deleteSync(recursive: true);
    });
    const cardId = 'luna_default';
    final fixture = _ChatFixture();
    final role = find.byKey(LunaChatListScreen.roleTileKey(cardId));
    final unread = find.descendant(of: role, matching: find.byType(Badge));
    await _mount(tester, fixture, cardId: cardId);
    await _send(tester, '返回列表前发出的消息');
    await tester.pump(const Duration(milliseconds: 700));
    expect(_pillStatus(tester), LunaTopPillStatus.typing);

    await tester.tap(find.byKey(LunaChatScreen.backButtonKey));
    await tester.pumpAndSettle();
    await tester.tap(role);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 550));
    expect(_pillStatus(tester), LunaTopPillStatus.typing);
    expect(_retry('msg_1'), findsNothing);
    await tester.tap(find.byKey(LunaChatScreen.backButtonKey));
    await tester.pumpAndSettle();
    expect(unread, findsNothing);

    fixture.calls.single.result.complete(_reply(['返回列表后收到的回复']));
    await _finishMotion(tester);
    expect(unread, findsOneWidget);
    expect(find.text('返回列表后收到的回复'), findsOneWidget);
    await _flush(tester);
    final unreadHistory = await tester.runAsync<LunaChatHistorySnapshot?>(
      readPrivateHistory,
    );
    expect(unreadHistory?.conversations.single.hasUnread, isTrue);

    await tester.tap(role);
    await tester.pumpAndSettle();
    expect(find.text('返回列表后收到的回复'), findsOneWidget);
    expect(_retry('msg_1'), findsNothing);
    await tester.tap(find.byKey(LunaChatScreen.backButtonKey));
    await tester.pumpAndSettle();
    expect(unread, findsNothing);
    await _flush(tester);
    final readHistory = await tester.runAsync<LunaChatHistorySnapshot?>(
      readPrivateHistory,
    );
    expect(readHistory?.conversations.single.hasUnread, isFalse);
    await tester.pumpWidget(const SizedBox.shrink());
    await readDurableDrafts(tester);
  });

  testWidgets('image generation delivers its saved photo after leaving chat', (
    tester,
  ) async {
    final storage = Directory.systemTemp.createTempSync('luna_unread_image_');
    LunaChatStorage.storageDirOverride = storage.path;
    addTearDown(() {
      LunaChatStorage.resetForTest();
      storage.deleteSync(recursive: true);
    });
    const cardId = 'luna_default';
    const png =
        'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8'
        '/x8AAwMCAO+vmioAAAAASUVORK5CYII=';
    final source = File('${storage.path}/fixture.png')
      ..writeAsBytesSync(base64Decode(png));
    const media = MethodChannel('com.luna.luna/media');
    final messenger = tester.binding.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(media, (call) async {
      expect(call.method, 'saveGeneratedMedia');
      return {'path': source.path, 'name': 'fixture.png'};
    });
    addTearDown(() => messenger.setMockMethodCallHandler(media, null));
    final config = LunaRustBridge.imageModelFor(cardId);
    final original = config.value;
    config.value = const ImageProviderConfigDto(
      protocol: ImageApiProtocol.openAiImages,
      baseUrl: 'http://127.0.0.1:8888/v1',
      primaryModel: 'fixture',
      models: [],
      quality: ImageQuality.auto,
      hasApiKey: false,
      apiKeyPreview: '',
      inheritsTextApiKey: false,
    );
    addTearDown(() => config.value = original);
    final image = _ImageFixture();
    addTearDown(LunaRustBridge.useMockMemoryApi(image));
    final fixture = _ChatFixture();
    await _mount(tester, fixture, cardId: cardId);
    await _send(tester, '生成一张测试图片');
    fixture.calls.single.result.complete(
      _reply(
        [],
        imageGenRequest: const ImageGenDirectiveDto(
          prompt: 'fixture image',
          isGif: false,
          useImg2Img: false,
        ),
      ),
    );
    await tester.pump();
    expect(image.requestedCardId, cardId);
    await tester.tap(find.byKey(LunaChatScreen.backButtonKey));
    await tester.pumpAndSettle();
    expect(find.byType(Badge), findsNothing);

    image.result.complete(
      const GeneratedImageResultDto(
        ok: true,
        statusCode: 200,
        latencyMs: 20,
        mimeType: 'image/png',
        base64Data: png,
        isSpriteSheetForGif: false,
        errorMessage: '',
        usedModel: 'fixture',
      ),
    );
    for (
      var frame = 0;
      frame < 30 && find.byType(Badge).evaluate().isEmpty;
      frame++
    ) {
      await tester.runAsync(
        () => Future<void>.delayed(const Duration(milliseconds: 10)),
      );
      await tester.pump(const Duration(milliseconds: 100));
    }
    expect(find.byType(Badge), findsOneWidget);
    expect(find.text('[图片]'), findsOneWidget);
    await tester.tap(find.byKey(LunaChatListScreen.roleTileKey(cardId)));
    await tester.pumpAndSettle();
    expect(_retry('msg_1'), findsNothing);
    expect(_feedMessages(tester).last.isUser, isFalse);
    expect(_feedMessages(tester).last.photos.single.name, 'fixture.png');
    await _flush(tester);
    await tester.pumpWidget(const SizedBox.shrink());
    await readDurableDrafts(tester);
  });

  testWidgets(
    'foreground image failure preserves text and reaction and overlaps reading wait',
    (tester) async {
      final cardId = LunaRustBridge.defaultCharacterCardId;
      final config = LunaRustBridge.imageModelFor(cardId);
      final original = config.value;
      config.value = const ImageProviderConfigDto(
        protocol: ImageApiProtocol.openAiImages,
        baseUrl: 'http://127.0.0.1:8888/v1',
        primaryModel: 'fixture',
        models: [],
        quality: ImageQuality.auto,
        hasApiKey: false,
        apiKeyPreview: '',
        inheritsTextApiKey: false,
      );
      addTearDown(() => config.value = original);
      final image = _ImageFixture();
      addTearDown(LunaRustBridge.useMockMemoryApi(image));
      final fixture = _ChatFixture();
      await _mount(tester, fixture, cardId: cardId);
      await _send(tester, '讲一段稍微长一点的话并且顺便画一张你想象里的傍晚晚霞吧');
      fixture.calls.single.result.complete(
        _reply(
          ['图没出来也没关系'],
          reactionEmoji: '🌙',
          imageGenRequest: const ImageGenDirectiveDto(
            prompt: 'fixture failed image',
            isGif: false,
            useImg2Img: false,
          ),
        ),
      );
      // Image generation must start immediately instead of waiting for readyToTypeMs.
      await tester.pump();
      expect(image.requestedCardId, cardId);

      image.result.complete(
        const GeneratedImageResultDto(
          ok: false,
          statusCode: 500,
          latencyMs: 20,
          mimeType: 'image/png',
          base64Data: '',
          isSpriteSheetForGif: false,
          errorMessage: 'upstream error',
          usedModel: 'fixture',
        ),
      );
      for (var i = 0; i < 40; i++) {
        await tester.pump(const Duration(milliseconds: 500));
        if (_feedMessages(tester).any((m) => !m.isUser && m.text == '图没出来也没关系')) {
          break;
        }
      }
      expect(find.text('图片生成失败，请稍后重试'), findsOneWidget);
      expect(_retry('msg_1'), findsNothing);
      final msgs = _feedMessages(tester);
      expect(msgs.any((m) => !m.isUser && m.text == '图没出来也没关系'), isTrue);
      expect(msgs.firstWhere((m) => m.isUser).reactionEmoji, '🌙');
      await _flush(tester);
      await tester.pumpWidget(const SizedBox.shrink());
      await readDurableDrafts(tester);
    },
  );

  testWidgets('an unread chat slides to the first unpinned slot', (
    tester,
  ) async {
    const unreadCardId = 'unread_role';
    const readCardId = 'read_role';
    final library = LunaRustBridge.personaLibrary.value;
    final defaultCard = library.cards.first;
    LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
      activeCardId: defaultCard.id,
      cards: [
        defaultCard,
        _extraRole(unreadCardId, '新消息角色'),
        _extraRole(readCardId, '已读角色'),
      ],
    );
    addTearDown(() => LunaRustBridge.personaLibrary.value = library);

    const pinned = LunaConversationSummary(
      id: 'chat_1',
      title: '置顶角色',
      isPinned: true,
      characterCardId: 'luna_default',
    );
    const incoming = LunaConversationSummary(
      id: 'chat_2',
      title: '新消息角色',
      characterCardId: unreadCardId,
    );
    const read = LunaConversationSummary(
      id: 'chat_3',
      title: '已读角色',
      characterCardId: readCardId,
    );
    var hasUnread = false;
    late StateSetter update;
    await tester.pumpWidget(
      MaterialApp(
        theme: buildLunaTheme(),
        home: StatefulBuilder(
          builder: (_, setState) {
            update = setState;
            return LunaChatListScreen(
              conversations: [
                pinned,
                incoming.copyWith(hasUnread: hasUnread),
                read,
              ],
              conversationPreview: (id) => LunaChatStorage.previewForMessages(
                const {
                      'chat_2': [
                        LunaChatMessage(
                          id: 'earlier',
                          text: '早先的消息',
                          sender: LunaMessageSender.ai,
                          sentAtMs: 1000,
                        ),
                        LunaChatMessage(
                          id: 'visible',
                          text: '最后一条可见消息',
                          sender: LunaMessageSender.ai,
                        ),
                        LunaChatMessage(
                          id: 'queued',
                          text: '尚未投递的消息',
                          sender: LunaMessageSender.ai,
                          sentAtMs: 3000,
                          replyDeferred: true,
                        ),
                      ],
                      'chat_3': [
                        LunaChatMessage(
                          id: 'read',
                          text: '另一条已读消息',
                          sender: LunaMessageSender.ai,
                          sentAtMs: 2000,
                        ),
                      ],
                    }[id] ??
                    const [],
              ),
              draftPreviewFor: (_) => null,
              onOpenRole: (_) => update(() => hasUnread = false),
              onCreateRole: () {},
              onTogglePinRole: (_) {},
              onClearRoleChat: (_) async {},
              onDeleteRole: (_) async {},
            );
          },
        ),
      ),
    );
    await tester.pumpAndSettle();
    final moving = find.text('新消息角色');
    final pinnedName = find.text(LunaRustBridge.displayNameFor(defaultCard.id));
    final readName = find.text('已读角色');
    final badge = find.descendant(
      of: find.byKey(LunaChatListScreen.roleTileKey(unreadCardId)),
      matching: find.byType(Badge),
    );
    final before = tester.getTopLeft(moving).dy;
    final firstUnpinned = tester.getTopLeft(readName).dy;
    final top = tester.getTopLeft(pinnedName).dy;
    expect(top, lessThan(firstUnpinned));
    expect(firstUnpinned, lessThan(before));
    expect(find.text('最后一条可见消息'), findsOneWidget);
    expect(find.text('尚未投递的消息'), findsNothing);

    update(() => hasUnread = true);
    await tester.pump();
    expect(badge, findsOneWidget);
    expect(tester.getTopLeft(moving).dy, closeTo(before, 1));
    await tester.pump(const Duration(milliseconds: 16));
    await tester.pump(const Duration(milliseconds: 80));
    expect(tester.getTopLeft(pinnedName).dy, closeTo(top, 1));
    expect(
      tester.getTopLeft(moving).dy,
      inExclusiveRange(firstUnpinned, before),
    );
    await tester.pumpAndSettle();
    expect(tester.getTopLeft(pinnedName).dy, closeTo(top, 1));
    expect(tester.getTopLeft(moving).dy, closeTo(firstUnpinned, 1));
    expect(tester.getTopLeft(readName).dy, closeTo(before, 1));

    await tester.tap(moving);
    await tester.pumpAndSettle();
    expect(badge, findsNothing);
    expect(tester.getTopLeft(pinnedName).dy, closeTo(top, 1));
    expect(tester.getTopLeft(readName).dy, closeTo(firstUnpinned, 1));
    expect(tester.getTopLeft(moving).dy, closeTo(before, 1));
  });

  testWidgets(
    'slow replies show a reaction before the bubble and clear it on interruption',
    (tester) async {
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '晚安');
      expect(
        fixture.calls.single.interactionContext.singleUserMessageId,
        'msg_1',
      );
      fixture.calls.single.result.complete(
        _reply(['旧回复'], reactionEmoji: '❤️', latencyMs: 1100),
      );
      final badge = find.byKey(LunaChatFeed.reactionBadgeKey('msg_1'));
      for (var frame = 0; frame < 5 && badge.evaluate().isEmpty; frame++) {
        await tester.pump();
      }
      expect(badge, findsOneWidget);
      expect(_feedMessages(tester).first.reactionEmoji, '❤️');
      expect(find.text('旧回复'), findsNothing);
      await tester.pump(const Duration(milliseconds: 239));
      expect(find.text('旧回复'), findsNothing);

      await _send(tester, '还想说一句');
      expect(badge, findsNothing);
      expect(
        fixture.calls.last.messages.single.bubbles!.map((b) => b.text),
        ['晚安', '还想说一句'],
      );
      expect(fixture.calls.last.interactionContext.singleUserMessageId, isNull);
      fixture.calls.last.result.complete(
        _reply(['合并后才发送'], replyToMessageId: 'msg_1'),
      );
      await _finishMotion(tester);
      final messages = _feedMessages(tester);
      expect(messages.last.replyToMessageId, 'msg_1');
      expect(
        messages.every(
          (message) => message.replyTurnId == null && !message.hasReaction,
        ),
        isTrue,
      );
      expect(find.text('旧回复'), findsNothing);
    },
  );

  testWidgets(
    'segment quotes use Rust delivery indices and return with persisted history',
    (tester) async {
      final storage = Directory.systemTemp.createTempSync(
        'luna_segment_quotes_',
      );
      LunaChatStorage.storageDirOverride = storage.path;
      addTearDown(() {
        LunaChatStorage.resetForTest();
        storage.deleteSync(recursive: true);
      });
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '想看海', waitForMerge: false);
      await _send(tester, '晚上吃关东煮');
      final sources = _feedMessages(tester)
          .where((message) => message.isUser)
          .toList();
      expect(sources, hasLength(2));
      fixture.calls.single.result.complete(
        _reply(
          ['我在呢', '晚上给你留一份', '那就先出门看海'],
          replyToMessageId: sources.first.id,
          segmentQuotes: [
            ReplySegmentQuoteDto(segmentIndex: 1, messageId: sources.last.id),
            ReplySegmentQuoteDto(segmentIndex: 2, messageId: sources.first.id),
          ],
        ),
      );
      await _finishMotion(tester);
      final delivered = _feedMessages(tester)
          .where((message) => !message.isUser)
          .toList();
      expect(delivered.map((message) => message.text), [
        '我在呢',
        '晚上给你留一份',
        '那就先出门看海',
      ]);
      expect(delivered.map((message) => message.replyToMessageId), [
        null,
        sources.last.id,
        sources.first.id,
      ]);
      await _flush(tester);
      await tester.pumpWidget(const SizedBox.shrink());
      await _mount(tester, fixture);
      await _send(tester, '你刚才引用了哪两句？');
      await pumpUntilIo(tester, () => fixture.calls.length == 2);
      final assistant = fixture.calls.last.messages.singleWhere(
        (turn) => turn.role == 'assistant',
      );
      expect(assistant.content, isEmpty);
      expect(assistant.bubbles!.map((b) => b.text), [
        '我在呢',
        '晚上给你留一份',
        '那就先出门看海',
      ]);
      expect(assistant.bubbles!.map((b) => b.replyQuote?.text), [
        null,
        '晚上吃关东煮',
        '想看海',
      ]);
      expect(assistant.bubbles!.map((b) => b.replyQuote?.targetMessageId), [
        null,
        sources.last.id,
        sources.first.id,
      ]);
      expect(assistant.bubbles!.map((b) => b.replyQuote?.source), [
        null,
        ReplyQuoteSource.user,
        ReplyQuoteSource.user,
      ]);
      fixture.calls.last.result.complete(_reply(['刚才说的关东煮和看海呀']));
      await _finishMotion(tester);
      await _flush(tester);
      await tester.pumpWidget(const SizedBox.shrink());
      // Drain the separate composer draft writer before deleting the fixture.
      await readDurableDrafts(tester);
    },
  );

  testWidgets(
    'fast replies wait only for the unread portion and filter a quote of the sole current bubble',
    (tester) async {
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '想你' * 35);
      fixture.calls.single.result.complete(
        _reply(
          ['我也一直很想你'],
          reactionEmoji: '👍🏽',
          replyToMessageId: 'msg_1',
          latencyMs: 450,
        ),
      );
      await tester.pump();
      final badge = find.byKey(LunaChatFeed.reactionBadgeKey('msg_1'));
      await tester.pump(const Duration(milliseconds: 2069));
      expect(badge, findsNothing);
      await tester.pump(const Duration(milliseconds: 1));
      expect(badge, findsOneWidget);
      expect(find.text('我也一直很想你'), findsNothing);
      await _finishMotion(tester);
      expect(_feedMessages(tester).last.replyToMessageId, isNull);
      expect(_feedMessages(tester).first.reactionEmoji, '👍🏽');
    },
  );

  testWidgets(
    'reaction streaks follow completed send groups across restart and quiet delivery',
    (tester) async {
      final storage = Directory.systemTemp.createTempSync(
        'luna_chat_reactions_',
      );
      LunaChatStorage.storageDirOverride = storage.path;
      addTearDown(() {
        LunaChatStorage.resetForTest();
        storage.deleteSync(recursive: true);
      });
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '今天先到这', waitForMerge: false);
      await _send(tester, '晚安');
      expect(fixture.calls.single.interactionContext.consecutiveReactions, 0);
      fixture.calls.single.result.complete(
        _reply([], reactionEmoji: '🌙', latencyMs: 1100, followupDelay: 3),
      );
      await tester.pumpAndSettle(const Duration(milliseconds: 16));
      expect(_feedMessages(tester).map((message) => message.replyGroupId), [
        'msg_1',
        'msg_1',
      ]);
      expect(_feedMessages(tester).map((message) => message.reactionEmoji), [
        null,
        '🌙',
      ]);
      await _flush(tester);
      await tester.pumpWidget(const SizedBox.shrink());
      await _mount(tester, fixture);

      expect(_feedMessages(tester).last.reactionEmoji, '🌙');
      await _send(tester, '真的想你');
      await pumpUntilIo(tester, () => fixture.calls.length == 2);
      expect(fixture.calls.last.interactionContext.consecutiveReactions, 1);
      fixture.calls.last.result.complete(
        _reply([], reactionEmoji: '❤️', latencyMs: 1100),
      );
      await tester.pump();
      await _send(tester, '明天继续');
      await pumpUntilIo(tester, () => fixture.calls.length == 3);
      expect(fixture.calls.last.interactionContext.consecutiveReactions, 2);
      expect(fixture.calls.last.interactionContext.userTurnsSinceRecall, 3);
      expect(
        fixture.calls.last.interactionContext.singleUserMessageId,
        'msg_4',
      );
      expect(fixture.calls.last.messages.single.bubbles, hasLength(4));
      fixture.calls.last.result.complete(
        _reply([], silentCompletion: true, followupDelay: 3),
      );
      await tester.pumpAndSettle(const Duration(milliseconds: 16));
      expect(_feedMessages(tester).last.replyTurnId, isNull);
      expect(_feedMessages(tester).last.replyState, isNull);
      expect(_feedMessages(tester).last.hasReaction, isFalse);
      await tester.pump(const Duration(seconds: 12));
      expect(fixture.calls, hasLength(3));

      await _send(tester, '你也是');
      await pumpUntilIo(tester, () => fixture.calls.length == 4);
      expect(fixture.calls.last.interactionContext.consecutiveReactions, 0);
      fixture.calls.last.result.complete(
        _reply(['我记得你那句'], replyToMessageId: 'msg_2'),
      );
      await _finishMotion(tester);
      expect(_feedMessages(tester).last.replyToMessageId, 'msg_2');
      await _flush(tester);
      await tester.pumpWidget(const SizedBox.shrink());
      await readDurableDrafts(tester);
    },
  );

  testWidgets(
    'a recall keeps the draft readable and waits quietly before typing the correction',
    (tester) async {
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '接着说');
      fixture.calls.single.result.complete(
        _reply(
          ['🏳️‍🌈重新说'],
          reactionEmoji: '🌙',
          latencyMs: 1100,
          recallDirective: const RecallDirectiveDto(
            draft: '先说到这',
            precedingSegments: 0,
          ),
        ),
      );
      await tester.pump();
      expect(find.byKey(LunaChatFeed.reactionBadgeKey('msg_1')), findsNothing);
      for (var i = 0; i < 32 && find.text('先说到这').evaluate().isEmpty; i++) {
        await tester.pump(const Duration(milliseconds: 50));
      }
      expect(find.text('先说到这'), findsOneWidget);

      final draft = find.text('先说到这');
      await tester.pump(const Duration(milliseconds: 1300));
      expect(draft, findsOneWidget);
      for (int i = 0; i < 26 && draft.evaluate().isNotEmpty; i++) {
        await tester.pump(const Duration(milliseconds: 50));
      }
      expect(draft, findsNothing);
      expect(_pillStatus(tester), LunaTopPillStatus.idle);
      await tester.pump(const Duration(milliseconds: 749));
      expect(_pillStatus(tester), LunaTopPillStatus.idle);
      for (
        int i = 0;
        i < 34 && _pillStatus(tester) != LunaTopPillStatus.typing;
        i++
      ) {
        await tester.pump(const Duration(milliseconds: 50));
      }
      expect(_pillStatus(tester), LunaTopPillStatus.typing);
      await tester.pump(const Duration(milliseconds: 1200));
      expect(find.text('🏳️‍🌈重新说'), findsNothing);
      await _finishMotion(tester);
      expect(find.text('🏳️‍🌈重新说'), findsOneWidget);
      expect(find.byKey(LunaChatFeed.reactionBadgeKey('msg_1')), findsNothing);
    },
  );

  testWidgets('detaching and cold start keep the scheduled suffix', (
    tester,
  ) async {
    final storage = Directory.systemTemp.createTempSync('luna_chat_retry_');
    LunaChatStorage.storageDirOverride = storage.path;
    addTearDown(() {
      LunaChatStorage.resetForTest();
      storage.deleteSync(recursive: true);
    });
    final fixture = _ChatFixture();
    await _mount(tester, fixture);
    await _send(tester, '交付中断的用户消息');
    fixture.calls.single.result.complete(_reply(['已验证的前缀', '已验证且尚未投递的后缀']));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 3500));
    final prefixKey = find.byKey(LunaChatFeed.aiBubbleKey('msg_2'));
    expect(prefixKey, findsOneWidget);
    expect(find.text('已验证且尚未投递的后缀'), findsNothing);

    await _lifecycle(tester, AppLifecycleState.paused);
    await _lifecycle(tester, AppLifecycleState.detached);
    await _flush(tester);
    final partial = (await readWidgetPrivateHistory(tester))!;
    final suffix = partial.messagesByConversation.values.single.last;
    final due = suffix.deliveryTiming!.deliverAtMs.toInt();
    expect(suffix.replyDeferred, isTrue);
    expect(suffix.sentAtMs, isNull);

    await tester.pumpWidget(const SizedBox.shrink());
    final restarted = LunaChatEngine(chatCompletion: fixture.complete);
    addTearDown(restarted.dispose);
    await pumpUntilIo(tester, () => restarted.historyHydrated);
    final card = LunaRustBridge.activeCharacterCard.id;
    await restarted.enterRoleChat(card);
    expect(_retry('msg_1'), findsNothing);
    List<String> visible() =>
        restarted.visibleMessagesForCard(card).map((m) => m.text).toList();
    expect(visible(), ['交付中断的用户消息', '已验证的前缀']);
    await tester.pump(
      Duration(milliseconds: due - clock.now().millisecondsSinceEpoch - 1),
    );
    expect(visible(), hasLength(2));
    await tester.pump(const Duration(milliseconds: 1));
    await tester.pumpAndSettle();
    expect(visible().last, '已验证且尚未投递的后缀');
    expect(fixture.calls, hasLength(1));
    await _flush(tester);
    final reload = (await readWidgetPrivateHistory(tester))!;
    final segments = reload.messagesByConversation.values.single.where(
      (m) => !m.isUser,
    );
    expect(segments.map((m) => m.replyGroupId), ['msg_1', 'msg_1']);
    expect(segments.last.sentAtMs, due);
    expect(segments.every((m) => m.replyTurnId == null), isTrue);
    await tester.pumpWidget(const SizedBox.shrink());
    await readDurableDrafts(tester);
  });

  testWidgets(
    'typing delays the next request and clearing the draft releases it',
    (tester) async {
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '第一句', waitForMerge: false);
      await tester.pump(const Duration(seconds: 2));
      await tester.enterText(find.byType(TextField), '我还在打字');
      await tester.pump(const Duration(milliseconds: 1499));
      expect(fixture.calls, isEmpty);
      await tester.enterText(find.byType(TextField), '');
      await tester.pump();
      expect(fixture.calls.single.messages.single.bubbles!.single.text, '第一句');
      fixture.calls.single.result.complete(_reply(['好呀！']));
      await _finishMotion(tester);
    },
  );

  testWidgets(
    'the first send caps continuous typing and later sends at 6500 ms',
    (tester) async {
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '第一句', waitForMerge: false);
      for (var second = 1; second <= 5; second++) {
        await tester.pump(const Duration(seconds: 1));
        await tester.enterText(find.byType(TextField), '草稿 $second');
        expect(fixture.calls, isEmpty);
      }
      await _send(tester, '第二句', waitForMerge: false);
      await tester.pump(const Duration(milliseconds: 1499));
      await tester.enterText(find.byType(TextField), '这句尚未发送');
      expect(fixture.calls, isEmpty);
      await tester.pump(const Duration(milliseconds: 1));
      expect(
        fixture.calls.single.messages.single.bubbles!.map((b) => b.text),
        ['第一句', '第二句'],
      );
      expect(find.text('这句尚未发送'), findsOneWidget);
      fixture.calls.single.result.complete(_reply(['收到！']));
      await _finishMotion(tester);
      expect(fixture.calls, hasLength(1));
    },
  );

  testWidgets('switching chats keeps a pending send and its unsent draft', (
    tester,
  ) async {
    _withTwoRoles('other_role', '另一个角色');
    final fixture = _ChatFixture();
    await _mount(tester, fixture, cardId: 'luna_default');
    await _send(tester, '切换前发送', waitForMerge: false);
    await tester.pump(const Duration(seconds: 2));
    await tester.enterText(find.byType(TextField), '切换前草稿');
    await tester.pump(const Duration(milliseconds: 300));
    expect(fixture.calls, isEmpty);
    await _switchToRole(tester, 'other_role');
    await _send(tester, '新对话');
    expect(
      fixture.calls.map(
        (call) => call.messages.single.bubbles!.single.text,
      ),
      ['切换前发送', '新对话'],
    );
    fixture.calls.first.result.complete(_reply(['前一角色答复']));
    fixture.calls.last.result.complete(_reply(['好！']));
    await _finishMotion(tester);
    await _switchToRole(tester, 'luna_default');
    expect(find.text('切换前草稿'), findsOneWidget);
    expect(find.text('前一角色答复'), findsOneWidget);
  });

  testWidgets('two open turns deliver independently across a role switch', (
    tester,
  ) async {
    _withTwoRoles('other_role', '另一个角色');
    final fixture = _ChatFixture();
    await _mount(tester, fixture, cardId: 'luna_default');
    await _send(tester, '合并的第一句', waitForMerge: false);
    await tester.pump(const Duration(milliseconds: 150));
    await _send(tester, '合并的第二句', waitForMerge: false);
    expect(fixture.calls, isEmpty);
    await tester.pump(const Duration(milliseconds: 2199));
    expect(fixture.calls, isEmpty);
    await tester.pump(const Duration(milliseconds: 1));
    expect(
      fixture.calls.single.messages.single.bubbles!.map((b) => b.text),
      ['合并的第一句', '合并的第二句'],
    );
    expect(fixture.calls.single.timeContext!.currentUserText, '合并的第一句\n合并的第二句');
    expect(fixture.calls.single.timeContext!.isFirstTurn, isTrue);

    await _switchToRole(tester, 'other_role');
    await _send(tester, '另一会话');
    expect(fixture.calls, hasLength(2));
    expect(fixture.calls[1].timeContext!.isFirstTurn, isTrue);
    expect(
      fixture.calls[1].conversationId,
      isNot(fixture.calls[0].conversationId),
    );
    fixture.calls[0].result.complete(_reply(['上一会话迟到的回复']));
    fixture.calls[1].result.complete(_reply(['当前会话正常回复']));
    await _finishMotion(tester);
    expect(find.text('当前会话正常回复'), findsOneWidget);
    expect(find.text('上一会话迟到的回复'), findsNothing);

    await _switchToRole(tester, 'luna_default');
    expect(_retry('msg_1'), findsNothing);
    expect(_retry('msg_2'), findsNothing);
    expect(find.text('上一会话迟到的回复'), findsOneWidget);
    expect(find.text('当前会话正常回复'), findsNothing);
    expect(fixture.calls, hasLength(2));
  });

  testWidgets('interactionContext carries recentReactions across DM turns', (
    tester,
  ) async {
    final fixture = _ChatFixture();
    await _mount(tester, fixture);
    await _send(tester, '早安呀');
    fixture.calls.last.result.complete(_reply(['早安！'], reactionEmoji: '☕'));
    await _finishMotion(tester);

    await _send(tester, '喝咖啡吗');
    final recent = fixture.calls.last.interactionContext.recentReactions;
    expect(recent, isNotNull);
    expect(recent, hasLength(1));
    expect(recent!.single.fromUser, isFalse);
    expect(recent.single.emoji, '☕');
    expect(recent.single.excerpt, '早安呀');
    fixture.calls.last.result.complete(_reply(['走，喝一杯']));
    await _finishMotion(tester);
  });

  testWidgets(
    'chatReady records cache hit summary in LunaDiagnostics when usage present',
    (tester) async {
      await tester.runAsync(LunaDiagnostics.clear);
      addTearDown(LunaDiagnostics.clear);
      final fixture = _ChatFixture();
      await _mount(tester, fixture);

      await _send(tester, '测试缓存日志');
      fixture.calls.last.result.complete(
        _reply(['命中了'], cachedInputTokens: 4120, totalInputTokens: 4800),
      );
      await _finishMotion(tester);

      final withCache = LunaDiagnostics.entries.value.firstWhere(
        (entry) => entry.event == LunaEvent.chatReady,
      );
      expect(withCache.detail, '缓存命中 4120/4800 (85%) · 1轮/1气泡 · 裁剪=否');

      await tester.runAsync(LunaDiagnostics.clear);
      await _send(tester, '测试无usage静默省略');
      fixture.calls.last.result.complete(_reply(['普通回复']));
      await _finishMotion(tester);

      final withoutCache = LunaDiagnostics.entries.value.firstWhere(
        (entry) => entry.event == LunaEvent.chatReady,
      );
      expect(withoutCache.detail, '3轮/3气泡 · 裁剪=否');
    },
  );

  test(
    'DM dispatch emits pure authored bubbles with separated metadata and quote targetMessageId',
    () async {
      final storage = Directory.systemTemp.createTempSync('luna_pure_bubbles_');
      LunaChatStorage.storageDirOverride = storage.path;
      const media = MethodChannel('com.luna.luna/media');
      final messenger =
          TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(media, (_) async => null);
      addTearDown(() {
        messenger.setMockMethodCallHandler(media, null);
        LunaChatStorage.resetForTest();
        storage.deleteSync(recursive: true);
      });
      final card = LunaRustBridge.activeCharacterCard.id;
      const convId = 'chat_1';
      await seedPrivateHistory(
        LunaChatHistorySnapshot(
          conversations: [
            LunaConversationSummary(
              id: convId,
              title: '纯净气泡',
              characterCardId: card,
            ),
          ],
          messagesByConversation: {
            convId: const [
              LunaChatMessage(
                id: 'sys_1',
                sender: LunaMessageSender.ai,
                text: '初遇在雨夜',
                isSystemEvent: true,
                sentAtMs: 1000,
              ),
              LunaChatMessage(
                id: 'voice_1',
                sender: LunaMessageSender.user,
                text: '早上好',
                voicePath: 'voice_1.wav',
                sentAtMs: 2000,
              ),
              LunaChatMessage(
                id: 'call_line',
                sender: LunaMessageSender.ai,
                text: '喂听得到吗',
                callId: 'call_1',
                sentAtMs: 3000,
              ),
              LunaChatMessage(
                id: 'recalled_voice',
                sender: LunaMessageSender.ai,
                voicePath: 'rv.wav',
                photos: [
                  LunaPickedPhoto(path: '/missing/rv.jpg', name: 'rv.jpg'),
                ],
                recall: (text: '撤回的语音', atMs: 3500),
                sentAtMs: 3500,
              ),
              LunaChatMessage(
                id: 'recalled_call',
                sender: LunaMessageSender.ai,
                callId: 'call_2',
                photos: [
                  LunaPickedPhoto(path: '/missing/rc.jpg', name: 'rc.jpg'),
                ],
                recall: (text: '撤回的通话', atMs: 3600),
                sentAtMs: 3600,
              ),
              LunaChatMessage(
                id: 'snap_1',
                sender: LunaMessageSender.ai,
                text: '给你看记录',
                snapshotIds: ['voice_1', 'call_line'],
                sentAtMs: 4000,
              ),
              LunaChatMessage(
                id: 'stk_1',
                sender: LunaMessageSender.user,
                sticker: LunaStickerAttachment(
                  filePath: '/missing/s.png',
                  thumbPath: '/missing/s.thumb.png',
                  isAnimated: false,
                  width: 64,
                  height: 64,
                  description: '猫咪点头',
                ),
                sentAtMs: 5000,
              ),
              LunaChatMessage(
                id: 'photo_1',
                sender: LunaMessageSender.user,
                photos: [
                  LunaPickedPhoto(path: '/missing/p.jpg', name: 'p.jpg'),
                ],
                sentAtMs: 6000,
              ),
            ],
          },
          activeConversationId: convId,
          conversationSeq: 1,
          messageSeq: 6,
        ),
      );
      final fixture = _ChatFixture();
      final engine = LunaChatEngine(chatCompletion: fixture.complete);
      addTearDown(engine.dispose);
      await engine.enterRoleChat(card);
      expect(
        engine.sendMessage(
          cardId: card,
          scope: engine.composerScopeForCard(card),
          message: const LunaOutgoingMessage(text: '看到了', photos: []),
          photos: const [],
          quoteId: 'stk_1',
        ),
        isTrue,
      );
      await _waitFor(() => fixture.calls.isNotEmpty);
      final turns = fixture.calls.single.messages;
      expect(turns.every((t) => t.content.isEmpty && t.images.isEmpty), isTrue);
      final bubbles = turns.expand((t) => t.bubbles!).toList();
      final byId = {for (final b in bubbles) b.messageId: b};

      expect(byId['sys_1']!.kind, ChatBubbleKind.systemEvent);
      expect(byId['sys_1']!.text, '初遇在雨夜');
      expect(byId['voice_1']!.kind, ChatBubbleKind.voice);
      expect(byId['voice_1']!.text, '早上好');
      expect(byId['call_line']!.kind, ChatBubbleKind.call);
      expect(byId['call_line']!.text, '喂听得到吗');
      expect(byId['recalled_voice']!.kind, ChatBubbleKind.recalled);
      expect(byId['recalled_call']!.kind, ChatBubbleKind.recalled);
      expect(byId['snap_1']!.kind, ChatBubbleKind.normal);
      expect(byId['snap_1']!.hasSnapshot, isTrue);
      expect(byId['snap_1']!.text, '给你看记录');
      expect(byId['stk_1']!.kind, ChatBubbleKind.normal);
      expect(byId['stk_1']!.text, isEmpty);
      expect(byId['stk_1']!.stickerCaption, '猫咪点头');
      expect(byId['photo_1']!.kind, ChatBubbleKind.normal);
      expect(byId['photo_1']!.text, isEmpty);
      expect(byId['photo_1']!.hasUnencodedPhoto, isTrue);
      expect(byId['photo_1']!.images, isEmpty);

      final current = bubbles.last;
      expect(current.text, '看到了');
      expect(current.isCurrentTurn, isTrue);
      expect(current.batchId, current.messageId);
      expect(current.replyQuote!.targetMessageId, 'stk_1');
      expect(current.replyQuote!.source, ReplyQuoteSource.user);
      expect(byId['stk_1']!.isCurrentTurn, isFalse);
      fixture.calls.single.result.complete(_reply(['嗯嗯']));
    },
  );

  test(
    'DM prioritizes quoted historical photo ahead of newer photos within 16 MiB budget',
    () async {
      final storage = Directory.systemTemp.createTempSync('luna_quoted_photo_');
      LunaChatStorage.storageDirOverride = storage.path;
      const media = MethodChannel('com.luna.luna/media');
      final messenger =
          TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
      final encodeOrder = <String>[];
      final tenMib = 'A' * (10 * 1024 * 1024);
      messenger.setMockMethodCallHandler(media, (call) async {
        if (call.method == 'encodePhotoForVision') {
          final args = Map<String, dynamic>.from(call.arguments as Map);
          final path = args['path'] as String;
          encodeOrder.add(path);
          return {'mimeType': 'image/jpeg', 'base64': tenMib};
        }
        return null;
      });
      addTearDown(() {
        messenger.setMockMethodCallHandler(media, null);
        LunaChatStorage.resetForTest();
        storage.deleteSync(recursive: true);
      });
      final card = LunaRustBridge.activeCharacterCard.id;
      const convId = 'chat_1';
      await seedPrivateHistory(
        LunaChatHistorySnapshot(
          conversations: [
            LunaConversationSummary(
              id: convId,
              title: '引用保活',
              characterCardId: card,
            ),
          ],
          messagesByConversation: const {
            convId: [
              LunaChatMessage(
                id: 'old_photo',
                sender: LunaMessageSender.user,
                photos: [
                  LunaPickedPhoto(path: '/quoted.jpg', name: 'quoted.jpg'),
                ],
                sentAtMs: 1000,
              ),
              LunaChatMessage(
                id: 'a1',
                sender: LunaMessageSender.ai,
                text: '第一张收到',
                sentAtMs: 2000,
              ),
              LunaChatMessage(
                id: 'new_photo',
                sender: LunaMessageSender.user,
                photos: [
                  LunaPickedPhoto(path: '/newer.jpg', name: 'newer.jpg'),
                ],
                sentAtMs: 3000,
              ),
              LunaChatMessage(
                id: 'a2',
                sender: LunaMessageSender.ai,
                text: '第二张收到',
                sentAtMs: 4000,
              ),
            ],
          },
          activeConversationId: convId,
          conversationSeq: 1,
          messageSeq: 4,
        ),
      );
      final fixture = _ChatFixture();
      final engine = LunaChatEngine(chatCompletion: fixture.complete);
      addTearDown(engine.dispose);
      await engine.enterRoleChat(card);
      expect(
        engine.sendMessage(
          cardId: card,
          scope: engine.composerScopeForCard(card),
          message: const LunaOutgoingMessage(text: '看最早那张', photos: []),
          photos: const [],
          quoteId: 'old_photo',
        ),
        isTrue,
      );
      await _waitFor(() => fixture.calls.isNotEmpty);
      expect(encodeOrder, ['/quoted.jpg', '/newer.jpg']);
      final byId = {
        for (final b in fixture.calls.single.messages.expand((t) => t.bubbles!))
          b.messageId: b,
      };
      expect(byId['old_photo']!.images, hasLength(1));
      expect(byId['old_photo']!.images.single.sourceMessageId, 'old_photo');
      expect(byId['old_photo']!.hasUnencodedPhoto, isFalse);
      expect(byId['new_photo']!.images, isEmpty);
      expect(byId['new_photo']!.hasUnencodedPhoto, isTrue);
      fixture.calls.single.result.complete(_reply(['看到了']));
    },
  );

  test(
    'old unanswered GIF request does not pollute current turn userAskedForGif',
    () async {
      final storage = Directory.systemTemp.createTempSync('luna_gif_isolate_');
      LunaChatStorage.storageDirOverride = storage.path;
      final card = LunaRustBridge.activeCharacterCard.id;
      final imageConfig = LunaRustBridge.imageModelFor(card);
      final originalImageConfig = imageConfig.value;
      imageConfig.value = const ImageProviderConfigDto(
        protocol: ImageApiProtocol.openAiImages,
        baseUrl: 'http://127.0.0.1:8888/v1',
        primaryModel: 'fixture',
        models: [],
        quality: ImageQuality.auto,
        hasApiKey: false,
        apiKeyPreview: '',
        inheritsTextApiKey: false,
      );
      final imageFixture = _ImageFixture();
      final resetImage = LunaRustBridge.useMockMemoryApi(imageFixture);
      addTearDown(() {
        resetImage();
        imageConfig.value = originalImageConfig;
        LunaChatStorage.resetForTest();
        storage.deleteSync(recursive: true);
      });
      const convId = 'chat_1';
      await seedPrivateHistory(
        LunaChatHistorySnapshot(
          conversations: [
            LunaConversationSummary(
              id: convId,
              title: '隔离',
              characterCardId: card,
            ),
          ],
          messagesByConversation: const {
            convId: [
              LunaChatMessage(
                id: 'old_unanswered',
                sender: LunaMessageSender.user,
                text: '给我画一张动图',
                replyTurnId: 'old_batch',
                sentAtMs: 1000,
              ),
            ],
          },
          activeConversationId: convId,
          conversationSeq: 1,
          messageSeq: 1,
        ),
      );
      final fixture = _ChatFixture();
      final engine = LunaChatEngine(chatCompletion: fixture.complete);
      addTearDown(engine.dispose);
      await engine.enterRoleChat(card);
      expect(
        engine.sendMessage(
          cardId: card,
          scope: engine.composerScopeForCard(card),
          message: const LunaOutgoingMessage(text: '今天天气不错', photos: []),
          photos: const [],
          quoteId: null,
        ),
        isTrue,
      );
      await _waitFor(() => fixture.calls.isNotEmpty);
      final call = fixture.calls.single;
      final bubbles = call.messages.single.bubbles!;
      expect(bubbles.map((b) => b.messageId), ['old_unanswered', 'msg_2']);
      expect(bubbles.map((b) => b.isCurrentTurn), [false, true]);
      expect(bubbles.map((b) => b.batchId), [null, 'msg_2']);
      expect(call.timeContext!.currentUserText, '今天天气不错');
      call.result.complete(_reply(['嗯，风很舒服']));
      await _waitFor(
        () => engine.visibleMessagesForCard(card).last.text == '嗯，风很舒服',
      );
      expect(imageFixture.requestedCardId, isNull);
    },
  );
}
