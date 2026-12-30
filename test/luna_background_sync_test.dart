import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:clock/clock.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/main.dart';
import 'package:luna/luna_chat_engine.dart';
import 'package:luna/luna_chat_screen.dart';
import 'package:luna/luna_home_page.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/luna_chat_list_screen.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/screens/startup_agreement.dart';
import 'package:luna/services/luna_background_bridge.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_voice.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/proactive.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/api/reply_delivery.dart';
import 'package:luna/src/rust/api/stickers.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_top_status_pill.dart';

import 'support/luna_test_io.dart';
import 'support/private_chat_fixture.dart';

class _SyncMemoryMock extends RustLibApi {
  final List<String> syncedConvIds = <String>[];
  final List<String> deletedConvIds = <String>[];

  @override
  Future<void> crateApiCharacterMemoryReconcileMemoryHistory({
    required List<String> conversationIds,
  }) async {}

  @override
  Future<void> crateApiCharacterMemoryDeleteConversationMemoryHistory({
    required String conversationId,
    required String cardId,
  }) async => deletedConvIds.add(conversationId);

  @override
  Future<MemoryCheckpointDto> crateApiCharacterMemoryReadMemoryCheckpoint({
    required String conversationId,
    required String cardId,
  }) async => const MemoryCheckpointDto(
    recalledCount: 0,
    indexedCount: 0,
    timedCount: 0,
    lastMessageId: '',
    lastSentAtMs: 0,
    lastIsUser: false,
    historyVersion: 0,
    retainedStart: 0,
  );

  @override
  Future<MemoryCheckpointDto>
  crateApiCharacterMemorySyncConversationMemoryHistory({
    required MemoryHistorySyncDto history,
  }) async {
    syncedConvIds.add(history.conversationId);
    return MemoryCheckpointDto(
      recalledCount: 0,
      indexedCount: history.messages.length,
      timedCount: history.messages.length,
      lastMessageId: history.messages.lastOrNull?.id ?? '',
      lastSentAtMs: history.messages.lastOrNull?.sentAtMs ?? 0,
      lastIsUser: history.messages.lastOrNull?.isUser ?? false,
      historyVersion: 1,
      retainedStart: 0,
    );
  }

  @override
  int crateApiLunaCoreStartLunaRequest() => 1;

  @override
  int crateApiReplyDeliveryReplyReadingMs({
    required ReplyAttention attention,
    required int characters,
    required int photos,
  }) => 1500;

  @override
  String crateApiLunaCoreLunaRequestProcessId() => 'widget-test-process';

  @override
  void crateApiLunaCoreCancelLunaRequest({required int id}) {}

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

Future<void> _drainDiskIo(WidgetTester tester) async {
  bool? flushed;
  unawaited(LunaChatStorage.flushPending().then((v) => flushed = v));
  for (int i = 0; i < 60; i++) {
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 10)),
    );
    await tester.pump();
    if (flushed != null && i >= 3) break;
  }
}

Future<void> _mountAppWithStorage(WidgetTester tester) async {
  await tester.pumpWidget(
    MaterialApp(theme: buildLunaTheme(), home: const LunaHomePage()),
  );
  for (int i = 0; i < 60; i++) {
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 10)),
    );
    await tester.pump();
  }
  await _drainDiskIo(tester);
  for (int i = 0; i < 15; i++) {
    await tester.pump(const Duration(milliseconds: 40));
  }
}

Future<void> _lifecycle(WidgetTester tester, AppLifecycleState state) async {
  await tester.binding.defaultBinaryMessenger.handlePlatformMessage(
    SystemChannels.lifecycle.name,
    SystemChannels.lifecycle.codec.encodeMessage(state.toString()),
    (_) {},
  );
}

void main() {
  final messenger =
      TestWidgetsFlutterBinding.ensureInitialized().defaultBinaryMessenger;
  const vaultChannel = MethodChannel('com.luna.luna/vault');
  const bgChannel = MethodChannel('com.luna.luna/background');

  setUp(() {
    LunaBackgroundBridge.resetForTest();
    LunaRustBridge.resetProactiveTestOverrides();
    messenger.setMockMethodCallHandler(vaultChannel, (call) async {
      if (call.method == 'loadAgreementVersion') {
        return LunaStartupAgreement.version;
      }
      return null;
    });
  });

  tearDown(() {
    LunaBackgroundBridge.resetForTest();
    LunaRustBridge.resetProactiveTestOverrides();
    LunaChatStorage.resetForTest();
    messenger.setMockMethodCallHandler(vaultChannel, null);
    messenger.setMockMethodCallHandler(bgChannel, null);
  });

  testWidgets(
    'Cold start atomically merges detached_reply, proactive, and quick_reply before ack, sorts list, sets unread, and queues memory',
    (tester) async {
      final tempDir = Directory.systemTemp.createTempSync('luna_inbox_merge_');
      LunaChatStorage.storageDirOverride = tempDir.path;
      addTearDown(() {
        if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
      });

      final originalLib = LunaRustBridge.personaLibrary.value;
      final defaultCard = originalLib.cards.first;
      const roleB = CharacterCardDto(
        id: 'role_pro',
        name: '夏树',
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
        scene: '住在海边小镇，周末喜欢去灯塔散步。',
      );
      LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
        activeCardId: defaultCard.id,
        cards: [defaultCard, roleB],
      );
      addTearDown(() => LunaRustBridge.personaLibrary.value = originalLib);

      // Persist pre-existing snapshot with an in-flight user bubble `msg_1`.
      await tester.runAsync(() async {
        await seedPrivateHistory(
          LunaChatHistorySnapshot(
            conversations: [
              LunaConversationSummary(
                id: 'chat_1',
                title: '刚刚出发了',
                characterCardId: defaultCard.id,
              ),
            ],
            messagesByConversation: {
              'chat_1': const [
                LunaChatMessage(
                  id: 'msg_1',
                  sender: LunaMessageSender.user,
                  text: '刚刚出发了',
                  sentAtMs: 1000,
                  replyTurnId: 'msg_1',
                  replyState: LunaReplyState.pending,
                ),
              ],
            },
            activeConversationId: null,
            conversationSeq: 1,
            messageSeq: 1,
          ),
        );
      });

      final memoryMock = _SyncMemoryMock();
      final disposeMock = LunaRustBridge.useMockMemoryApi(memoryMock);
      addTearDown(disposeMock);

      final imgFile = File('${tempDir.path}/bg_photo.png')
        ..writeAsBytesSync(<int>[1, 2, 3, 4]);

      final pendingEvents = <BackgroundInboxEventDto>[
        BackgroundInboxEventDto(
          seq: 1,
          eventId: 'evt_reply_1',
          kind: 'detached_reply',
          cardId: defaultCard.id,
          conversationId: 'chat_1',
          replyTurnId: 'msg_1',
          aiSegments: const ['路上注意安全呀', '到了和我说一声'],
          postImageSegments: const ['顺便给你看窗外'],
          reactionEmoji: '🫶',
          segmentQuotes: const [],
          typingRhythm: ReplyTypingRhythm.steady,
          generatedImagePath: imgFile.path,
          generatedImageMime: 'image/png',
          generatedImageIsSpriteSheet: false,
          createdAtMs: 2000,
          localOffsetMinutes: 480,
          ok: true,
          errorMessage: '',
        ),
        const BackgroundInboxEventDto(
          seq: 2,
          eventId: 'evt_pro_1',
          kind: 'proactive',
          cardId: 'role_pro',
          conversationId: '',
          aiSegments: ['海边起风啦', '你想不想看日落？'],
          postImageSegments: [],
          segmentQuotes: [],
          typingRhythm: ReplyTypingRhythm.steady,
          generatedImageIsSpriteSheet: false,
          createdAtMs: 5000,
          localOffsetMinutes: 480,
          ok: true,
          errorMessage: '',
        ),
        const BackgroundInboxEventDto(
          seq: 3,
          eventId: 'evt_qr_1',
          kind: 'quick_reply',
          cardId: 'role_pro',
          conversationId: '',
          userMessageId: 'qr_user_1',
          userText: '想看呀，等我下班',
          userSentAtMs: 6000,
          aiSegments: ['好呀，我就在长椅这里等你'],
          postImageSegments: [],
          segmentQuotes: [],
          typingRhythm: ReplyTypingRhythm.steady,
          generatedImageIsSpriteSheet: false,
          createdAtMs: 7000,
          localOffsetMinutes: 480,
          ok: true,
          errorMessage: '',
        ),
      ];

      final ackedIds = <String>[];
      LunaRustBridge.listInboxEventsOverrideForTest = () async =>
          List<BackgroundInboxEventDto>.from(pendingEvents);
      LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async {
        ackedIds.addAll(ids);
        pendingEvents.removeWhere((e) => ids.contains(e.eventId));
      };
      LunaRustBridge.listActiveDetachedJobsOverrideForTest = () async =>
          const <DetachedJobStatusDto>[];

      messenger.setMockMethodCallHandler(bgChannel, (call) async => null);

      await _mountAppWithStorage(tester);

      // All 3 events were acked only after disk save succeeded.
      expect(ackedIds, ['evt_reply_1', 'evt_pro_1', 'evt_qr_1']);
      expect(pendingEvents, isEmpty);

      // role_pro (7000ms) sorted ABOVE defaultCard (2000ms) and has an unread badge.
      final roleBKey = find.byKey(LunaChatListScreen.roleTileKey('role_pro'));
      final defaultKey = find.byKey(
        LunaChatListScreen.roleTileKey(defaultCard.id),
      );
      expect(
        tester.getTopLeft(roleBKey).dy,
        lessThan(tester.getTopLeft(defaultKey).dy),
      );
      expect(
        find.descendant(of: roleBKey, matching: find.byType(Badge)),
        findsOneWidget,
      );
      expect(find.text('好呀，我就在长椅这里等你'), findsOneWidget);

      // Memory sync queued & ran for both conversations.
      expect(memoryMock.syncedConvIds, contains('chat_1'));

      // Open defaultCard chat -> retry button is gone, reaction & segments & image present.
      await tester.tap(defaultKey);
      await tester.pumpAndSettle();
      expect(find.byKey(LunaChatFeed.retryButtonKey('msg_1')), findsNothing);
      expect(find.text('路上注意安全呀'), findsOneWidget);
      expect(find.text('到了和我说一声'), findsOneWidget);
      expect(find.text('顺便给你看窗外'), findsOneWidget);
      expect(find.text('🫶'), findsOneWidget);

      // Verify persisted snapshot on disk contains all merged messages.
      await _drainDiskIo(tester);
      final saved = await readWidgetPrivateHistory(tester);
      expect(
        saved!.messagesByConversation['chat_1']!.where((m) => !m.isUser).length,
        4, // 2 pre + 1 image + 1 post
      );
      expect(saved.messagesByConversation['chat_1']!.first.replyState, isNull);

      // Open role_pro chat -> unread clears and quick_reply + proactive bubbles show.
      await tester.tap(find.byKey(LunaChatScreen.backButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(roleBKey);
      await tester.pumpAndSettle();
      expect(find.text('海边起风啦'), findsOneWidget);
      expect(find.text('想看呀，等我下班'), findsOneWidget);
      expect(find.text('好呀，我就在长椅这里等你'), findsOneWidget);
    },
  );

  testWidgets(
    'detached reply finds its owner behind the first page before ack',
    (tester) async {
      final dir = Directory.systemTemp.createTempSync('luna_late_inbox_');
      LunaChatStorage.storageDirOverride = dir.path;
      addTearDown(() => dir.deleteSync(recursive: true));
      final card = LunaRustBridge.defaultCharacterCardId;
      const chat = 'chat_1';
      const count = 250;
      await tester.runAsync(
        () => seedPrivateHistory(
          LunaChatHistorySnapshot(
            conversations: [
              LunaConversationSummary(
                id: chat,
                title: '历史',
                characterCardId: card,
              ),
            ],
            messagesByConversation: {
              chat: [
                for (var i = 1; i <= count; i++)
                  LunaChatMessage(
                    id: 'msg_$i',
                    sender: LunaMessageSender.user,
                    text: '消息$i',
                    sentAtMs: 1000 + i,
                    replyTurnId: i == 2 ? 'msg_2' : null,
                    replyState: i == 2 ? LunaReplyState.pending : null,
                  ),
              ],
            },
            activeConversationId: null,
            conversationSeq: 1,
            messageSeq: count,
          ),
        ),
      );
      final events = [
        BackgroundInboxEventDto(
          seq: 1,
          eventId: 'late',
          kind: 'detached_reply',
          cardId: card,
          conversationId: chat,
          replyTurnId: 'msg_2',
          aiSegments: const ['补回的回复'],
          postImageSegments: const [],
          segmentQuotes: const [],
          replyToMessageId: 'msg_1',
          typingRhythm: ReplyTypingRhythm.steady,
          generatedImageIsSpriteSheet: false,
          createdAtMs: 3000,
          localOffsetMinutes: 480,
          ok: true,
          errorMessage: '',
        ),
      ];
      final db = privateChatFixture(dir.path);
      LunaRustBridge.listInboxEventsOverrideForTest = () async => [...events];
      LunaRustBridge.listActiveDetachedJobsOverrideForTest = () async =>
          const [];
      LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async {
        expect(ids, ['late']);
        expect(db.messages[chat]![2].text, '补回的回复');
        events.clear();
      };
      messenger.setMockMethodCallHandler(bgChannel, (call) async => null);
      await _mountAppWithStorage(tester);
      await pumpUntilIo(tester, () => events.isEmpty);
      final rows = db.messages[chat]!;
      expect(rows, hasLength(count + 1));
      expect(rows[1].replyState, isNull);
      expect(rows[2].replyToMessageId, 'msg_1');
      expect(rows.last.id, 'msg_250');
    },
  );

  testWidgets(
    'Inbox events stay pending when the single-chat transaction fails',
    (tester) async {
      final tempDir = Directory.systemTemp.createTempSync('luna_ack_guard_');
      LunaChatStorage.storageDirOverride = tempDir.path;
      addTearDown(() {
        if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
      });

      final defaultCard = LunaRustBridge.defaultCharacterCardId;
      var attempted = false;
      privateChatFixture(tempDir.path).beforeCommit = (_) async {
        attempted = true;
        throw '单聊写入失败';
      };

      final ackedIds = <String>[];
      LunaRustBridge.listInboxEventsOverrideForTest = () async => [
        BackgroundInboxEventDto(
          seq: 1,
          eventId: 'evt_unacked',
          kind: 'proactive',
          cardId: defaultCard,
          conversationId: '',
          aiSegments: const ['别丢了这条消息'],
          postImageSegments: const [],
          segmentQuotes: const [],
          typingRhythm: ReplyTypingRhythm.steady,
          generatedImageIsSpriteSheet: false,
          createdAtMs: 3000,
          localOffsetMinutes: 480,
          ok: true,
          errorMessage: '',
        ),
      ];
      LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async {
        ackedIds.addAll(ids);
      };
      messenger.setMockMethodCallHandler(bgChannel, (call) async => null);

      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();

      await pumpUntilIo(tester, () => attempted);
      expect(ackedIds, isEmpty);
    },
  );

  for (final ending in ['text', 'reaction', 'silent']) {
    testWidgets(
      'Detached lifecycle restores its pending owner and delivers $ending',
      (tester) async {
        final tempDir = Directory.systemTemp.createTempSync('luna_detached_');
        LunaChatStorage.storageDirOverride = tempDir.path;
        addTearDown(() {
          if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
        });

        LunaBackgroundBridge.isAndroidOverride = true;
        final defaultCard = LunaRustBridge.activeCharacterCard;
        final prevModel = LunaRustBridge.textModelFor(defaultCard.id).value;
        LunaRustBridge.textModelFor(defaultCard.id)
            .value = const ProviderConfigDto(
          protocol: ApiProtocol.openAiCompatible,
          baseUrl: 'http://localhost:8080/v1',
          primaryModel: 'test-model',
          models: [],
          hasApiKey: true,
          apiKeyPreview: 'sk-***',
          contextLength: 128000,
          contextThreshold: 100000,
          reasoningEffort: ReasoningEffort.off,
        );
        addTearDown(
          () => LunaRustBridge.textModelFor(defaultCard.id).value = prevModel,
        );

        final submittedPayloads = <Map<String, dynamic>>[];
        var activeJobs = <DetachedJobStatusDto>[];
        final pendingEvents = <BackgroundInboxEventDto>[];

        LunaRustBridge.listInboxEventsOverrideForTest = () async =>
            List<BackgroundInboxEventDto>.from(pendingEvents);
        LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async {
          pendingEvents.removeWhere((e) => ids.contains(e.eventId));
        };
        LunaRustBridge.listActiveDetachedJobsOverrideForTest = () async =>
            List<DetachedJobStatusDto>.from(activeJobs);

        messenger.setMockMethodCallHandler(bgChannel, (call) async {
          if (call.method == 'submitDetachedJob') {
            final args = call.arguments as Map<Object?, Object?>;
            final decoded = jsonDecode(
              utf8.decode(args['payload'] as List<int>),
            ) as Map<String, dynamic>;
            submittedPayloads.add(decoded);
            final jobId = decoded['job_id'] as String;
            activeJobs = [
              DetachedJobStatusDto(
                jobId: jobId,
                kind: 'chat_reply',
                cardId: defaultCard.id,
                conversationId: decoded['conversation_id'] as String,
                replyTurnId: decoded['reply_turn_id'] as String?,
                status: 'running',
                errorMessage: '',
                createdAtMs: 1000,
                updatedAtMs: 1000,
              ),
            ];
            return <String, Object?>{'jobId': jobId, 'status': 'running'};
          }
          return null;
        });

        await _mountAppWithStorage(tester);

        await tester.tap(
          find.byKey(LunaChatListScreen.roleTileKey(defaultCard.id)),
        );
        await tester.pumpAndSettle();
        await waitForComposer(tester);

        // Send a message and IMMEDIATELY go to Home (`paused`) and `detached`
        // inside the 2.2s merge window.
        await tester.enterText(find.byType(TextField), '立刻切后台也能发出去');
        await tester.pump();
        await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
        await tester.pump();

        await _lifecycle(tester, AppLifecycleState.paused);
        await _drainDiskIo(tester);
        await _lifecycle(tester, AppLifecycleState.detached);
        await _drainDiskIo(tester);

        // Merge window flushed immediately -> submitted detached job to Android.
        expect(submittedPayloads, hasLength(1));
        expect(submittedPayloads.single['card_id'], defaultCard.id);
        expect(submittedPayloads.single['reply_turn_id'], 'msg_1');
        expect(find.byKey(LunaChatFeed.retryButtonKey('msg_1')), findsNothing);

        // Simulate cold restart while `job_msg_1` is STILL running in shortService.
        await _lifecycle(tester, AppLifecycleState.resumed);
        if (ending == 'text') {
          await tester.pumpWidget(const SizedBox.shrink());
          await tester.pump();
          await _mountAppWithStorage(tester);
          expect(find.byKey(LunaChatListScreen.screenKey), findsOneWidget);

          await tester.tap(
            find.byKey(LunaChatListScreen.roleTileKey(defaultCard.id)),
          );
          await tester.pump();
          await tester.pump(const Duration(milliseconds: 200));

          // Re-attached cleanly: pending user message has NO red retry icon, and top pill shows typing!
          expect(
            find.byKey(LunaChatFeed.retryButtonKey('msg_1')),
            findsNothing,
          );
          final pill = tester.widget<LunaTopStatusLiquidPill>(
            find.byKey(LunaChatScreen.topCenterCapsuleKey),
          );
          expect(pill.effectiveStatus, LunaTopPillStatus.typing);
        }

        // Now shortService completes in background and notifies Flutter.
        activeJobs = const [];
        pendingEvents.add(
          BackgroundInboxEventDto(
            seq: 1,
            eventId: 'evt_detached_done',
            kind: 'detached_reply',
            cardId: defaultCard.id,
            conversationId: 'chat_1',
            replyTurnId: 'msg_1',
            aiSegments: ending == 'text' ? const ['后台顺利生成完啦'] : const [],
            silentCompletion: ending == 'silent',
            reactionEmoji: ending == 'reaction' ? '🌙' : null,
            followupDelaySec: ending == 'text' ? null : 3,
            postImageSegments: const [],
            segmentQuotes: const [],
            typingRhythm: ReplyTypingRhythm.steady,
            generatedImageIsSpriteSheet: false,
            createdAtMs: 5000,
            localOffsetMinutes: 480,
            ok: true,
            errorMessage: '',
          ),
        );

        final nativeMsg = const StandardMethodCodec().encodeMethodCall(
          MethodCall('onDetachedJobUpdated', <String, Object?>{
            'jobId': submittedPayloads.single['job_id'],
            'cardId': defaultCard.id,
            'status': 'completed',
          }),
        );
        await messenger.handlePlatformMessage(
          'com.luna.luna/background',
          nativeMsg,
          (_) {},
        );
        await pumpUntilIo(tester, () => pendingEvents.isEmpty);
        await tester.pumpAndSettle();

        expect(
          find.text('后台顺利生成完啦'),
          ending == 'text' ? findsOneWidget : findsNothing,
        );
        expect(find.byKey(LunaChatFeed.retryButtonKey('msg_1')), findsNothing);
        expect(
          find.text('🌙'),
          ending == 'reaction' ? findsOneWidget : findsNothing,
        );
        await tester.pump(const Duration(seconds: 12));
        expect(submittedPayloads, hasLength(1));
        final settledPill = tester.widget<LunaTopStatusLiquidPill>(
          find.byKey(LunaChatScreen.topCenterCapsuleKey),
        );
        expect(settledPill.effectiveStatus, LunaTopPillStatus.idle);
        await tester.pumpWidget(const SizedBox.shrink());
        await _drainDiskIo(tester);
        final saved = await readWidgetPrivateHistory(tester);
        final owner = saved!.messagesByConversation['chat_1']!.first;
        expect(owner.replyState, isNull);
        expect(owner.reactionEmoji, ending == 'reaction' ? '🌙' : isNull);
      },
    );
  }

  for (final kind in ['detached_reply', 'quick_reply', 'proactive']) {
    testWidgets(
      'resuming from the list splits $kind at its durable deadlines',
      (tester) async {
        final temp = Directory.systemTemp.createTempSync(
          'luna_scheduled_inbox_',
        );
        LunaChatStorage.storageDirOverride = temp.path;
        addTearDown(() => temp.deleteSync(recursive: true));
        final card = LunaRustBridge.activeCharacterCard.id;
        final events = <BackgroundInboxEventDto>[];
        LunaRustBridge.listInboxEventsOverrideForTest = () async => [...events];
        LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async =>
            events.removeWhere((e) => ids.contains(e.eventId));
        await _mountAppWithStorage(tester);

        await _lifecycle(tester, AppLifecycleState.paused);
        final now = clock.now().millisecondsSinceEpoch;
        final due = now + 4600;
        events.add(
          BackgroundInboxEventDto(
            seq: 1,
            eventId: 'scheduled_group',
            kind: kind,
            cardId: card,
            conversationId: 'chat_1',
            aiSegments: const ['第一条已到点', '第二条将到点'],
            postImageSegments: const [],
            segmentQuotes: const [],
            deliveryTiming: [
              ReplyDeliveryTiming(
                typingAtMs: now - 1000,
                deliverAtMs: now - 400,
              ),
              ReplyDeliveryTiming(typingAtMs: now + 1600, deliverAtMs: due),
            ],
            typingRhythm: ReplyTypingRhythm.steady,
            generatedImageIsSpriteSheet: false,
            createdAtMs: now - 2000,
            localOffsetMinutes: 480,
            ok: true,
            errorMessage: '',
          ),
        );
        await _lifecycle(tester, AppLifecycleState.resumed);
        await pumpUntilIo(
          tester,
          () => find.text('第一条已到点').evaluate().isNotEmpty,
        );
        await _drainDiskIo(tester);
        expect(events, hasLength(1));
        final tile = find.byKey(LunaChatListScreen.roleTileKey(card));
        expect(
          find.descendant(of: tile, matching: find.byType(Badge)),
          findsOneWidget,
        );
        expect(find.text('第一条已到点'), findsOneWidget);
        expect(find.text('第二条将到点'), findsNothing);
        final staged = (await readWidgetPrivateHistory(tester))!
            .messagesByConversation
            .values
            .single;
        expect(staged.first.sentAtMs, now - 400);
        expect(staged.last.sentAtMs, isNull);
        expect(staged.last.deliveryTiming!.deliverAtMs, due);

        await tester.pump(const Duration(milliseconds: 1600));
        expect(find.text('对方正在输入...'), findsOneWidget);
        await tester.tap(tile);
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 550));
        expect(find.text('第一条已到点'), findsOneWidget);
        expect(find.text('第二条将到点'), findsNothing);
        final remaining = due - clock.now().millisecondsSinceEpoch;
        await tester.pump(Duration(milliseconds: remaining - 1));
        expect(find.text('第二条将到点'), findsNothing);
        await tester.pump(const Duration(milliseconds: 1));
        await tester.pumpAndSettle();
        expect(find.text('第二条将到点'), findsOneWidget);
        await pumpUntilIo(tester, () => events.isEmpty);
        await _drainDiskIo(tester);
        final merged = (await readWidgetPrivateHistory(tester))!
            .messagesByConversation
            .values
            .single;
        expect(merged.map((m) => m.sentAtMs), [now - 400, due]);
        expect(merged.every((m) => !m.replyDeferred), isTrue);
        await tester.pumpWidget(const SizedBox.shrink());
        await readDurableDrafts(tester);
      },
    );
  }

  for (final keepImminent in [false, true]) {
    testWidgets(
      'trims the native notification schedule for a private inbox interruption keepImminent=$keepImminent',
      (tester) async {
        final temp = Directory.systemTemp.createTempSync('luna_inbox_cutoff_');
        LunaChatStorage.storageDirOverride = temp.path;
        addTearDown(() => temp.deleteSync(recursive: true));
        LunaBackgroundBridge.isAndroidOverride = true;
        final card = LunaRustBridge.activeCharacterCard.id;
        final now = clock.now().millisecondsSinceEpoch;
        final nextDue = now + 5400;
        const eventId = 'proactive_delivery';
        final events = [
          BackgroundInboxEventDto(
            seq: 1,
            eventId: eventId,
            kind: 'proactive',
            cardId: card,
            conversationId: 'chat_1',
            aiSegments: const ['已发出的前缀', '下一条', '已打断的后缀'],
            postImageSegments: const [],
            segmentQuotes: const [],
            deliveryTiming: [
              ReplyDeliveryTiming(typingAtMs: now - 600, deliverAtMs: now),
              ReplyDeliveryTiming(typingAtMs: now + 2500, deliverAtMs: nextDue),
              ReplyDeliveryTiming(
                typingAtMs: nextDue + 800,
                deliverAtMs: nextDue + 5400,
              ),
            ],
            typingRhythm: ReplyTypingRhythm.steady,
            generatedImageIsSpriteSheet: false,
            createdAtMs: now - 1000,
            localOffsetMinutes: 0,
            ok: true,
            errorMessage: '',
          ),
        ];
        LunaRustBridge.listInboxEventsOverrideForTest = () async => [...events];
        LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async =>
            events.removeWhere((event) => ids.contains(event.eventId));
        final notifiedCutoffs = <Object?>[];
        messenger.setMockMethodCallHandler(bgChannel, (call) async {
          if (call.method == 'trimRoleNotificationDelivery') {
            notifiedCutoffs.add(call.arguments);
          }
          return null;
        });

        var engine = LunaChatEngine();
        addTearDown(() => engine.dispose());
        await pumpUntilIo(tester, () => engine.historyHydrated);
        if (keepImminent) {
          await _drainDiskIo(tester);
          engine.dispose();
          engine = LunaChatEngine();
          await pumpUntilIo(tester, () => engine.historyHydrated);
        }
        await engine.enterRoleChat(card);
        List<String> visible() =>
            engine.visibleMessagesForCard(card).map((m) => m.text).toList();
        expect(visible(), ['已发出的前缀']);
        if (keepImminent) {
          await tester.pump(
            Duration(
              milliseconds: nextDue - clock.now().millisecondsSinceEpoch - 900,
            ),
          );
        }
        expect(
          engine.sendMessage(
            cardId: card,
            scope: engine.composerScopeForCard(card),
            message: LunaOutgoingMessage(text: '我想换个话题'),
            photos: const [],
            quoteId: null,
          ),
          isTrue,
        );

        await pumpUntilIo(
          tester,
          () => notifiedCutoffs.isNotEmpty && events.isEmpty,
        );
        expect(notifiedCutoffs.single, {
          'eventId': eventId,
          'keepThroughMs': keepImminent ? nextDue : 0,
        });
        final saved = (await readWidgetPrivateHistory(tester))!
            .messagesByConversation['chat_1']!;
        expect(
          saved.where((m) => m.replyDeferred).map((m) => m.text),
          keepImminent ? ['下一条'] : <String>[],
        );
        expect(saved.map((m) => m.text), [
          '已发出的前缀',
          if (keepImminent) '下一条',
          '我想换个话题',
        ]);

        engine.handleLifecycleState(AppLifecycleState.paused);
        await tester.pump(const Duration(seconds: 20));
        expect(visible().contains('下一条'), keepImminent);
        expect(visible().contains('已打断的后缀'), isFalse);
        await _drainDiskIo(tester);
        await readDurableDrafts(tester);
      },
    );
  }

  for (final prefixLanded in [false, true]) {
    testWidgets(
      'cancels native reply delivery and acks stale outcomes prefixLanded=$prefixLanded',
      (tester) async {
        final temp = Directory.systemTemp.createTempSync(
          'luna_detached_replace_',
        );
        LunaChatStorage.storageDirOverride = temp.path;
        addTearDown(() => temp.deleteSync(recursive: true));
        LunaBackgroundBridge.isAndroidOverride = true;
        final cardId = LunaRustBridge.activeCharacterCard.id;
        final model = LunaRustBridge.textModelFor(cardId);
        final original = model.value;
        addTearDown(() => model.value = original);
        model.value = const ProviderConfigDto(
          protocol: ApiProtocol.openAiCompatible,
          baseUrl: 'http://localhost:8080/v1',
          primaryModel: 'test-model',
          models: [],
          hasApiKey: true,
          apiKeyPreview: '',
          contextLength: 128000,
          contextThreshold: 100000,
          reasoningEffort: ReasoningEffort.off,
        );
        final events = <BackgroundInboxEventDto>[];
        final submitted = <Map<String, dynamic>>[];
        final canceled = <String>[];
        LunaRustBridge.listInboxEventsOverrideForTest = () async => [...events];
        LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async =>
            events.removeWhere((event) => ids.contains(event.eventId));
        messenger.setMockMethodCallHandler(bgChannel, (call) async {
          if (call.method == 'submitDetachedJob') {
            final args = call.arguments as Map;
            final job = jsonDecode(
              utf8.decode(args['payload'] as List<int>),
            ) as Map<String, dynamic>;
            submitted.add(job);
            return {'jobId': args['jobId'], 'status': 'running'};
          }
          if (call.method == 'cancelDetachedJob') {
            canceled.add(call.arguments as String);
          }
          return null;
        });
        await _mountAppWithStorage(tester);
        await tester.tap(find.byKey(LunaChatListScreen.roleTileKey(cardId)));
        await tester.pumpAndSettle();
        await waitForComposer(tester);
        Future<void> send(String text) async {
          await tester.enterText(find.byType(TextField), text);
          await tester.pump();
          await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
          await tester.pump(const Duration(milliseconds: 2300));
        }

        BackgroundInboxEventDto event(
          int seq,
          String turn,
          bool ok,
          List<String> texts, {
          List<ReplyDeliveryTiming>? timing,
        }) => BackgroundInboxEventDto(
          seq: seq,
          eventId: 'event_$seq',
          kind: 'detached_reply',
          cardId: cardId,
          conversationId: 'chat_1',
          replyTurnId: turn,
          userMessageId: turn,
          aiSegments: texts,
          postImageSegments: const [],
          segmentQuotes: const [],
          deliveryTiming: timing,
          typingRhythm: ReplyTypingRhythm.steady,
          generatedImageIsSpriteSheet: false,
          createdAtMs: clock.now().millisecondsSinceEpoch,
          localOffsetMinutes: 0,
          ok: ok,
          errorMessage: ok ? '' : 'stale failure',
        );

        await send('先说第一句');
        await pumpUntilIo(tester, () => submitted.length == 1);
        if (prefixLanded) {
          final now = clock.now().millisecondsSinceEpoch;
          events.add(
            event(
              1,
              'msg_1',
              true,
              ['已送达的前缀', '应该被取消的后缀'],
              timing: [
                ReplyDeliveryTiming(typingAtMs: now - 500, deliverAtMs: now),
                ReplyDeliveryTiming(
                  typingAtMs: now + 3000,
                  deliverAtMs: now + 7000,
                ),
              ],
            ),
          );
          await _lifecycle(tester, AppLifecycleState.paused);
          await _lifecycle(tester, AppLifecycleState.resumed);
          await pumpUntilIo(
            tester,
            () => find.text('已送达的前缀').evaluate().isNotEmpty,
          );
        }
        await send('再补第二句');
        await pumpUntilIo(tester, () => submitted.length == 2);
        expect(canceled, [submitted.first['job_id']]);
        expect(
          (submitted.last['messages'] as List<dynamic>).map(
            (turn) => ((turn as Map<String, dynamic>)['bubbles'] as List<dynamic>)
                .map((b) => (b as Map<String, dynamic>)['text'])
                .join('\n'),
          ),
          prefixLanded ? ['先说第一句', '已送达的前缀', '再补第二句'] : ['先说第一句\n再补第二句'],
        );

        final replacementId = submitted.last['reply_turn_id'] as String;
        events.addAll([
          event(2, 'msg_1', true, ['被替换的幽灵回复']),
          event(3, 'msg_1', false, []),
          event(4, replacementId, true, ['只回应合并后的一轮']),
        ]);
        await _lifecycle(tester, AppLifecycleState.paused);
        await _lifecycle(tester, AppLifecycleState.resumed);
        await pumpUntilIo(tester, () => events.isEmpty);
        await tester.pumpAndSettle();
        expect(find.text('被替换的幽灵回复'), findsNothing);
        expect(find.byKey(LunaChatFeed.retryButtonKey('msg_1')), findsNothing);
        expect(find.text('只回应合并后的一轮'), findsOneWidget);
        await _drainDiskIo(tester);
        final saved = (await readWidgetPrivateHistory(tester))!;
        expect(saved.messagesByConversation['chat_1']!.map((m) => m.text), [
          '先说第一句',
          if (prefixLanded) '已送达的前缀',
          '再补第二句',
          '只回应合并后的一轮',
        ]);
        await tester.pumpWidget(const SizedBox.shrink());
        await _drainDiskIo(tester);
        await readDurableDrafts(tester);
      },
    );
  }

  for (final pinned in [false, true]) {
    test(
      'clearing ${pinned ? 'a pinned' : 'an ordinary'} chat starts a new memory history',
      () async {
        final directory = await Directory.systemTemp.createTemp(
          'luna_clear_memory_',
        );
        LunaChatStorage.storageDirOverride = directory.path;
        final cardId = LunaRustBridge.activeCharacterCard.id;
        const oldId = 'chat_10';
        expect(
          await seedPrivateHistory(
            LunaChatHistorySnapshot(
              conversations: [
                LunaConversationSummary(
                  id: oldId,
                  title: 'Previous',
                  characterCardId: cardId,
                  isPinned: pinned,
                ),
              ],
              messagesByConversation: const {
                oldId: [
                  LunaChatMessage(
                    id: 'msg_90',
                    sender: LunaMessageSender.user,
                    text: 'Previous history',
                  ),
                ],
              },
              activeConversationId: oldId,
              conversationSeq: 10,
              messageSeq: 90,
            ),
          ),
          isTrue,
        );
        final memory = _SyncMemoryMock();
        final restoreMemory = LunaRustBridge.useMockMemoryApi(memory);
        final engine = LunaChatEngine();
        addTearDown(() async {
          engine.dispose();
          restoreMemory();
          await LunaChatStorage.flushPending();
          await directory.delete(recursive: true);
        });
        await engine.clearRoleChat(cardId);
        expect(memory.deletedConvIds, [oldId]);
        final replacement = engine.conversationForCard(cardId);
        expect(replacement?.id, pinned ? 'chat_11' : null);
        expect(
          engine.sendMessage(
            cardId: cardId,
            scope: engine.composerScopeForCard(cardId),
            message: const LunaOutgoingMessage(text: 'New synthetic history'),
            photos: [],
            quoteId: null,
          ),
          isTrue,
        );
        final limit = DateTime.now().add(const Duration(seconds: 8));
        while (!memory.syncedConvIds.contains('chat_11') &&
            DateTime.now().isBefore(limit)) {
          await Future<void>.delayed(const Duration(milliseconds: 25));
        }
        await LunaRustBridge.syncHistoryBeforeMemoryRefresh!(cardId);
        expect(memory.syncedConvIds, contains('chat_11'));
        expect(engine.conversationForCard(cardId)!.isPinned, pinned);
        final saved = (await readPrivateHistory())!;
        expect(saved.messagesByConversation.containsKey(oldId), isFalse);
        expect(saved.messagesByConversation['chat_11']!.first.id, 'msg_91');
      },
    );
  }

  testWidgets(
    'Persona AI 帮写场景 generates preview, allows editing, applies to 场景 field, and persists',
    (tester) async {
      final defaultCard = LunaRustBridge.activeCharacterCard;
      SceneDraftRequestDto? capturedRequest;
      const firstPreview = '住在城南老洋房二楼，平日午后在阳台上晒太阳，周末常去街角咖啡馆。';
      const secondPreview = '一到晴天就带着地图去山上看候鸟。';
      LunaRustBridge.sceneWriterOverrideForTest = (req) async {
        capturedRequest = req;
        return SceneDraftResultDto(
          ok: true,
          sceneText: req.previousScene == null ? firstPreview : secondPreview,
          errorMessage: '',
          usedModel: 'deepseek-test',
        );
      };

      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: PersonaScreen(cardId: defaultCard.id),
        ),
      );
      await tester.pumpAndSettle();

      await tester.scrollUntilVisible(
        find.byKey(PersonaScreen.sceneFieldKey),
        200,
        scrollable: find.byType(Scrollable).first,
      );
      await tester.pumpAndSettle();

      final generate = find.byKey(PersonaScreen.aiSceneGenerateButtonKey);
      await tester.tap(find.byKey(PersonaScreen.aiSceneButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(generate);
      await tester.pumpAndSettle();
      expect(capturedRequest?.currentScene, isEmpty);
      expect(capturedRequest?.previousScene, isNull);
      await tester.tap(find.text('取消'));
      await tester.pumpAndSettle();

      await tester.enterText(
        find.byKey(PersonaScreen.sceneFieldKey),
        '住在城南老洋房二楼',
      );
      await tester.tap(find.byKey(PersonaScreen.aiSceneButtonKey));
      await tester.pumpAndSettle();

      await tester.enterText(
        find.byKey(PersonaScreen.aiSceneHintFieldKey),
        '喜欢阳台的植物',
      );
      await tester.tap(find.byKey(PersonaScreen.aiSceneGenerateButtonKey));
      await tester.pumpAndSettle();

      expect(capturedRequest?.userHint, '喜欢阳台的植物');
      expect(capturedRequest?.currentScene, '住在城南老洋房二楼');
      expect(capturedRequest?.previousScene, isNull);
      expect(find.text(firstPreview), findsOneWidget);

      await tester.tap(generate);
      await tester.pumpAndSettle();
      expect(capturedRequest?.currentScene, isEmpty);
      expect(capturedRequest?.previousScene, firstPreview);
      expect(capturedRequest?.userHint, isEmpty);

      await tester.enterText(
        find.byKey(PersonaScreen.aiSceneHintFieldKey),
        '留下旧地图',
      );
      await tester.tap(generate);
      await tester.pumpAndSettle();
      expect(capturedRequest?.currentScene, secondPreview);
      expect(capturedRequest?.userHint, '留下旧地图');
      expect(capturedRequest?.previousScene, isNull);

      await tester.enterText(
        find.byKey(PersonaScreen.aiScenePreviewFieldKey),
        '住进山里的观测站',
      );
      await tester.tap(generate);
      await tester.pumpAndSettle();
      expect(capturedRequest?.currentScene, '住进山里的观测站');
      expect(capturedRequest?.previousScene, isNull);
      expect(capturedRequest?.userHint, isEmpty);

      // Edit preview freely before applying.
      await tester.enterText(
        find.byKey(PersonaScreen.aiScenePreviewFieldKey),
        '住在城南老洋房二楼，阳台养着龟背竹，周末常去街角咖啡馆。',
      );
      await tester.pump();
      await tester.tap(find.byKey(PersonaScreen.aiSceneApplyButtonKey));
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(PersonaScreen.saveButtonKey));
      await tester.pumpAndSettle();

      expect(
        LunaRustBridge.sceneForCard(defaultCard.id),
        '住在城南老洋房二楼，阳台养着龟背竹，周末常去街角咖啡馆。',
      );
    },
  );

  testWidgets(
    'detached_reply reports imageReady and imageFailed with non-blocking toast',
    (tester) async {
      final temp = Directory.systemTemp.createTempSync('luna_detached_img_');
      LunaChatStorage.storageDirOverride = temp.path;
      addTearDown(() => temp.deleteSync(recursive: true));
      await tester.runAsync(LunaDiagnostics.clear);
      addTearDown(LunaDiagnostics.clear);

      final card = LunaRustBridge.activeCharacterCard.id;
      final events = <BackgroundInboxEventDto>[];
      LunaRustBridge.listInboxEventsOverrideForTest = () async => [...events];
      LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async =>
          events.removeWhere((e) => ids.contains(e.eventId));
      addTearDown(LunaRustBridge.resetProactiveTestOverrides);

      final toasts = <({String message, bool isError})>[];
      final engine = LunaChatEngine(
        onToast: (message, {bool isError = false}) =>
            toasts.add((message: message, isError: isError)),
      );
      addTearDown(engine.dispose);
      await pumpUntilIo(tester, () => engine.historyHydrated);
      await engine.enterRoleChat(card);

      final imgFile = File('${temp.path}/ok.png')
        ..writeAsBytesSync(const [1, 2, 3]);
      final now = clock.now().millisecondsSinceEpoch;
      events.addAll([
        BackgroundInboxEventDto(
          seq: 1,
          eventId: 'evt_img_ok',
          kind: 'detached_reply',
          cardId: card,
          conversationId: 'chat_1',
          aiSegments: const ['拍照好啦'],
          postImageSegments: const [],
          segmentQuotes: const [],
          typingRhythm: ReplyTypingRhythm.steady,
          generatedImagePath: imgFile.path,
          generatedImageMime: 'image/png',
          generatedImageIsSpriteSheet: false,
          imageFailed: false,
          createdAtMs: now - 1000,
          localOffsetMinutes: 480,
          ok: true,
          errorMessage: '',
        ),
        BackgroundInboxEventDto(
          seq: 2,
          eventId: 'evt_img_fail',
          kind: 'detached_reply',
          cardId: card,
          conversationId: 'chat_1',
          aiSegments: const ['先跟你说一声'],
          postImageSegments: const [],
          segmentQuotes: const [],
          typingRhythm: ReplyTypingRhythm.steady,
          generatedImageIsSpriteSheet: false,
          imageFailed: true,
          createdAtMs: now - 500,
          localOffsetMinutes: 480,
          ok: true,
          errorMessage: '',
        ),
      ]);

      await engine.syncBackgroundInbox();
      await pumpUntilIo(tester, () => events.isEmpty);
      await tester.pumpAndSettle();

      expect(
        LunaDiagnostics.entries.value.where(
          (e) => e.event == LunaEvent.imageReady,
        ),
        hasLength(1),
      );
      expect(
        LunaDiagnostics.entries.value.where(
          (e) => e.event == LunaEvent.imageFailed,
        ),
        hasLength(1),
      );
      expect(toasts, [(message: '图片生成失败，请稍后重试', isError: true)]);
      expect(
        engine.visibleMessagesForCard(card).map((m) => m.text),
        containsAll(['拍照好啦', '先跟你说一声']),
      );
      await tester.pumpWidget(const SizedBox.shrink());
      await _drainDiskIo(tester);
    },
  );

  testWidgets(
    'detached_reply preserves followupDelay and sustain when localTurn was reconstructed',
    (tester) async {
      final temp = Directory.systemTemp.createTempSync(
        'luna_detached_followup_',
      );
      LunaChatStorage.storageDirOverride = temp.path;
      addTearDown(() => temp.deleteSync(recursive: true));
      await tester.runAsync(LunaDiagnostics.clear);
      addTearDown(LunaDiagnostics.clear);

      final card = LunaRustBridge.activeCharacterCard.id;
      final events = <BackgroundInboxEventDto>[];
      LunaRustBridge.listInboxEventsOverrideForTest = () async => [...events];
      LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async =>
          events.removeWhere((e) => ids.contains(e.eventId));
      addTearDown(LunaRustBridge.resetProactiveTestOverrides);

      final followupCalls = <ShortFollowupDto?>[];
      final engine = LunaChatEngine(
        chatCompletion:
            ({
              required List<ChatTurnInput> messages,
              required String conversationId,
              required int retainedStart,
              required String cardId,
              required int? requestId,
              required ChatInteractionContextDto interactionContext,
              ChatTimeContextDto? timeContext,
              String? systemPromptOverride,
            }) async {
              followupCalls.add(interactionContext.shortFollowup);
              return ChatReplyResultDto(
                ok: true,
                statusCode: 200,
                latencyMs: 10,
                replyText: '接着刚才的话往下说',
                segments: const ['接着刚才的话往下说'],
                postImageSegments: const [],
                silentCompletion: false,
                typingRhythm: ReplyTypingRhythm.steady,
                memoryUnavailable: false,
                errorMessage: '',
                usedModel: 'fixture',
                reasoningEffort: ReasoningEffort.off,
              );
            },
      );
      addTearDown(engine.dispose);
      await pumpUntilIo(tester, () => engine.historyHydrated);
      await engine.enterRoleChat(card);

      final now = clock.now().millisecondsSinceEpoch;
      events.add(
        BackgroundInboxEventDto(
          seq: 1,
          eventId: 'evt_reconstructed_followup',
          kind: 'detached_reply',
          cardId: card,
          conversationId: 'chat_1',
          aiSegments: const ['等一下，我还有句话要说'],
          postImageSegments: const [],
          segmentQuotes: const [],
          followupDelaySec: 3,
          followupSustain: true,
          typingRhythm: ReplyTypingRhythm.steady,
          generatedImageIsSpriteSheet: false,
          createdAtMs: now - 500,
          localOffsetMinutes: 480,
          ok: true,
          errorMessage: '',
        ),
      );

      await engine.syncBackgroundInbox();
      await pumpUntilIo(tester, () => events.isEmpty);
      await tester.pump(const Duration(seconds: 6));
      await tester.pumpAndSettle();

      expect(followupCalls, hasLength(1));
      expect(followupCalls.single?.sustain, isTrue);
      expect(engine.visibleMessagesForCard(card).map((m) => m.text), [
        '等一下，我还有句话要说',
        '接着刚才的话往下说',
      ]);
      await tester.pumpWidget(const SizedBox.shrink());
      await _drainDiskIo(tester);
    },
  );

  testWidgets(
    'detached_reply records prompt cache hit summary in LunaDiagnostics',
    (tester) async {
      final temp = Directory.systemTemp.createTempSync('luna_detached_cache_');
      LunaChatStorage.storageDirOverride = temp.path;
      addTearDown(() => temp.deleteSync(recursive: true));
      await tester.runAsync(LunaDiagnostics.clear);
      addTearDown(LunaDiagnostics.clear);

      final card = LunaRustBridge.activeCharacterCard.id;
      final events = <BackgroundInboxEventDto>[];
      LunaRustBridge.listInboxEventsOverrideForTest = () async => [...events];
      LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async =>
          events.removeWhere((e) => ids.contains(e.eventId));
      addTearDown(LunaRustBridge.resetProactiveTestOverrides);

      final engine = LunaChatEngine();
      addTearDown(engine.dispose);
      await pumpUntilIo(tester, () => engine.historyHydrated);
      await engine.enterRoleChat(card);

      final now = clock.now().millisecondsSinceEpoch;
      events.add(
        BackgroundInboxEventDto(
          seq: 1,
          eventId: 'evt_cache_hit',
          kind: 'detached_reply',
          cardId: card,
          conversationId: 'chat_1',
          aiSegments: const ['后台回复已到'],
          postImageSegments: const [],
          segmentQuotes: const [],
          typingRhythm: ReplyTypingRhythm.steady,
          generatedImageIsSpriteSheet: false,
          cachedInputTokens: 4120,
          totalInputTokens: 4800,
          createdAtMs: now - 500,
          localOffsetMinutes: 480,
          ok: true,
          errorMessage: '',
        ),
      );

      await engine.syncBackgroundInbox();
      await pumpUntilIo(tester, () => events.isEmpty);
      await tester.pumpAndSettle();

      final chatReady = LunaDiagnostics.entries.value.firstWhere(
        (entry) => entry.event == LunaEvent.chatReady,
      );
      expect(chatReady.detail, '缓存命中 4120/4800 (85%)');
      await tester.pumpWidget(const SizedBox.shrink());
      await _drainDiskIo(tester);
    },
  );

  testWidgets(
    'detached job payload serializes structured bubbles, media paths, stickers and quote target_message_id',
    (tester) async {
      final tempDir = Directory.systemTemp.createTempSync(
        'luna_detached_bubbles_',
      );
      LunaChatStorage.storageDirOverride = tempDir.path;
      const mediaChannel = MethodChannel('com.luna.luna/media');
      addTearDown(() {
        messenger.setMockMethodCallHandler(mediaChannel, null);
        if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
      });
      LunaBackgroundBridge.isAndroidOverride = true;
      final card = LunaRustBridge.activeCharacterCard;
      final prevModel = LunaRustBridge.textModelFor(card.id).value;
      LunaRustBridge.textModelFor(card.id).value = const ProviderConfigDto(
        protocol: ApiProtocol.openAiCompatible,
        baseUrl: 'http://localhost:8080/v1',
        primaryModel: 'test-model',
        models: [],
        hasApiKey: true,
        apiKeyPreview: 'sk-***',
        contextLength: 128000,
        contextThreshold: 100000,
        reasoningEffort: ReasoningEffort.off,
      );
      addTearDown(() => LunaRustBridge.textModelFor(card.id).value = prevModel);

      final stkFile = File('${tempDir.path}/s.png')
        ..writeAsBytesSync(const [1, 2, 3, 4]);
      final stkThumb = File('${tempDir.path}/s.thumb.png')
        ..writeAsBytesSync(const [5, 6, 7, 8]);
      await tester.runAsync(
        () => seedPrivateHistory(
          LunaChatHistorySnapshot(
            conversations: [
              LunaConversationSummary(
                id: 'chat_1',
                title: '气泡序列化',
                characterCardId: card.id,
              ),
            ],
            messagesByConversation: const {
              'chat_1': [
                LunaChatMessage(
                  id: 'm_photo',
                  sender: LunaMessageSender.user,
                  photos: [
                    LunaPickedPhoto(path: '/orig/p1.jpg', name: 'p1.jpg'),
                  ],
                  sentAtMs: 1000,
                ),
                LunaChatMessage(
                  id: 'm_ai_voice',
                  sender: LunaMessageSender.ai,
                  text: '看到了',
                  sentAtMs: 2000,
                ),
              ],
            },
            activeConversationId: 'chat_1',
            conversationSeq: 1,
            messageSeq: 2,
          ),
        ),
      );
      messenger.setMockMethodCallHandler(mediaChannel, (call) async {
        if (call.method == 'encodePhotoForVision') {
          final args = Map<String, dynamic>.from(call.arguments as Map);
          final path = args['path'] as String;
          if (path == '/orig/p1.jpg') {
            return {
              'mimeType': 'image/jpeg',
              'path': '/spool/job/p1.jpg',
              'byteLength': 512,
            };
          }
          if (path.endsWith('.thumb.png')) {
            return {'mimeType': 'image/png', 'base64': 'c3Rr'};
          }
        }
        return null;
      });
      final submitted = <Map<String, dynamic>>[];
      messenger.setMockMethodCallHandler(bgChannel, (call) async {
        if (call.method == 'submitDetachedJob') {
          final args = call.arguments as Map;
          submitted.add(
            jsonDecode(utf8.decode(args['payload'] as List<int>))
                as Map<String, dynamic>,
          );
          return {'jobId': args['jobId'], 'status': 'running'};
        }
        return null;
      });
      LunaRustBridge.listInboxEventsOverrideForTest = () async => const [];
      LunaRustBridge.listActiveDetachedJobsOverrideForTest = () async =>
          const [];

      await _mountAppWithStorage(tester);
      await tester.tap(find.byKey(LunaChatListScreen.roleTileKey(card.id)));
      await tester.pumpAndSettle();
      await waitForComposer(tester);

      final engine = tester
          .widget<LunaChatScreen>(find.byType(LunaChatScreen))
          .engine;
      String? sentStickerId;
      unawaited(
        engine
            .sendSticker(
              card.id,
              StickerDto(
                stickerId: 'stk_detached',
                filePath: stkFile.path,
                thumbPath: stkThumb.path,
                mimeType: 'image/png',
                isAnimated: false,
                width: 64,
                height: 64,
                sha256: 'detached-sticker-hash',
                sortOrder: 0,
                createdAtMs: 1000,
              ),
            )
            .then((id) => sentStickerId = id),
      );
      await pumpUntilIo(tester, () => sentStickerId != null);
      expect(
        engine.sendMessage(
          cardId: card.id,
          scope: engine.composerScopeForCard(card.id),
          message: const LunaOutgoingMessage(text: '看这张', photos: []),
          photos: const [],
          quoteId: 'm_photo',
        ),
        isTrue,
      );
      await tester.pump(const Duration(milliseconds: 2300));
      await pumpUntilIo(tester, () => submitted.isNotEmpty);

      final messages = (submitted.single['messages'] as List<dynamic>)
          .cast<Map<String, dynamic>>();
      expect(messages, hasLength(3));
      expect(
        messages.every((t) => (t['images'] as List<dynamic>).isEmpty),
        isTrue,
      );

      final firstBubble =
          (messages[0]['bubbles'] as List<dynamic>).single
              as Map<String, dynamic>;
      expect(firstBubble['message_id'], 'm_photo');
      expect(firstBubble['kind'], 'normal');
      expect(firstBubble['is_current_turn'], isFalse);
      final spoolImage =
          (firstBubble['images'] as List<dynamic>).single
              as Map<String, dynamic>;
      expect(spoolImage['file_path'], '/spool/job/p1.jpg');
      expect(spoolImage['source_message_id'], 'm_photo');
      expect(spoolImage.containsKey('base64_data'), isFalse);

      final tailBubbles = (messages[2]['bubbles'] as List<dynamic>)
          .cast<Map<String, dynamic>>();
      expect(tailBubbles, hasLength(2));
      final batchId = tailBubbles[0]['batch_id'] as String;
      expect(batchId, isNotEmpty);
      expect(tailBubbles[0]['message_id'], sentStickerId);
      expect(tailBubbles[0]['is_current_turn'], isTrue);
      expect(tailBubbles[0]['sticker_caption'], '');
      final stickerImg =
          (tailBubbles[0]['images'] as List<dynamic>).single
              as Map<String, dynamic>;
      expect(stickerImg['base64_data'], 'c3Rr');
      expect(stickerImg['is_sticker'], isTrue);
      expect(stickerImg['source_message_id'], sentStickerId);

      expect(tailBubbles[1]['message_id'], 'msg_4');
      expect(tailBubbles[1]['batch_id'], batchId);
      expect(tailBubbles[1]['text'], '看这张');
      expect(tailBubbles[1]['is_current_turn'], isTrue);
      expect(tailBubbles[1]['has_snapshot'], isFalse);
      expect(tailBubbles[1]['has_unencoded_photo'], isFalse);
      expect(tailBubbles[1]['is_mention_all'], isFalse);
      final quote = tailBubbles[1]['reply_quote'] as Map<String, dynamic>;
      expect(quote['source'], 'user');
      expect(quote['target_message_id'], 'm_photo');
      expect(quote['image_count'], 1);

      await tester.pumpWidget(const SizedBox.shrink());
      await _drainDiskIo(tester);
    },
  );

  testWidgets(
    'merged user bubbles recover together on background event.ok and fail together on !event.ok',
    (tester) async {
      final temp = Directory.systemTemp.createTempSync('luna_bug1_merge_');
      LunaChatStorage.storageDirOverride = temp.path;
      addTearDown(() {
        if (temp.existsSync()) temp.deleteSync(recursive: true);
      });
      final card = LunaRustBridge.activeCharacterCard.id;
      final events = <BackgroundInboxEventDto>[];
      LunaRustBridge.listInboxEventsOverrideForTest = () async => [...events];
      LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async =>
          events.removeWhere((e) => ids.contains(e.eventId));
      addTearDown(LunaRustBridge.resetProactiveTestOverrides);

      await tester.runAsync(
        () => seedPrivateHistory(
          LunaChatHistorySnapshot(
            conversations: [
              LunaConversationSummary(
                id: 'chat_1',
                title: '合并恢复',
                characterCardId: card,
              ),
            ],
            messagesByConversation: const {
              'chat_1': [
                LunaChatMessage(
                  id: 'u1',
                  sender: LunaMessageSender.user,
                  text: '第一句',
                  sentAtMs: 1000,
                  replyGroupId: 't_merge',
                  replyTurnId: 't_merge',
                  replyState: LunaReplyState.pending,
                ),
                LunaChatMessage(
                  id: 'u2',
                  sender: LunaMessageSender.user,
                  text: '第二句',
                  sentAtMs: 1100,
                  replyGroupId: 't_merge',
                  replyTurnId: 't_merge',
                  replyState: LunaReplyState.pending,
                ),
                LunaChatMessage(
                  id: 'u3',
                  sender: LunaMessageSender.user,
                  text: '失败第一句',
                  sentAtMs: 2000,
                  replyGroupId: 't_fail',
                  replyTurnId: 't_fail',
                  replyState: LunaReplyState.pending,
                ),
                LunaChatMessage(
                  id: 'u4',
                  sender: LunaMessageSender.user,
                  text: '失败第二句',
                  sentAtMs: 2100,
                  replyGroupId: 't_fail',
                  replyTurnId: 't_fail',
                  replyState: LunaReplyState.pending,
                ),
              ],
            },
            activeConversationId: 'chat_1',
            conversationSeq: 1,
            messageSeq: 4,
          ),
        ),
      );

      Future<void> enterAndWait(LunaChatEngine engine, String cardId) async {
        var done = false;
        unawaited(engine.enterRoleChat(cardId).whenComplete(() => done = true));
        await pumpUntilIo(tester, () => done);
      }

      final engine = LunaChatEngine();
      addTearDown(engine.dispose);
      await pumpUntilIo(tester, () => engine.historyHydrated);
      await enterAndWait(engine, card);

      final now = clock.now().millisecondsSinceEpoch;
      events.addAll([
        BackgroundInboxEventDto(
          seq: 1,
          eventId: 'evt_merge_ok',
          kind: 'detached_reply',
          cardId: card,
          conversationId: 'chat_1',
          replyTurnId: 't_merge',
          userMessageId: 'u2',
          aiSegments: const ['两句都收到啦'],
          postImageSegments: const [],
          segmentQuotes: const [],
          typingRhythm: ReplyTypingRhythm.steady,
          deliveryTiming: [
            ReplyDeliveryTiming(typingAtMs: now - 800, deliverAtMs: now - 500),
          ],
          generatedImageIsSpriteSheet: false,
          createdAtMs: now - 500,
          localOffsetMinutes: 480,
          ok: true,
          errorMessage: '',
        ),
        BackgroundInboxEventDto(
          seq: 2,
          eventId: 'evt_merge_fail',
          kind: 'detached_reply',
          cardId: card,
          conversationId: 'chat_1',
          replyTurnId: 't_fail',
          userMessageId: 'u4',
          aiSegments: const [],
          postImageSegments: const [],
          segmentQuotes: const [],
          typingRhythm: ReplyTypingRhythm.steady,
          generatedImageIsSpriteSheet: false,
          createdAtMs: now - 400,
          localOffsetMinutes: 480,
          ok: false,
          errorMessage: 'upstream timeout',
        ),
      ]);

      var synced = false;
      unawaited(engine.syncBackgroundInbox().whenComplete(() => synced = true));
      await pumpUntilIo(tester, () => synced && events.isEmpty);
      await tester.pumpAndSettle();

      final messages = engine.visibleMessagesForCard(card);
      final u1 = messages.firstWhere((m) => m.id == 'u1');
      final u2 = messages.firstWhere((m) => m.id == 'u2');
      final u3 = messages.firstWhere((m) => m.id == 'u3');
      final u4 = messages.firstWhere((m) => m.id == 'u4');
      expect(u1.replyState, isNull);
      expect(u1.replyTurnId, isNull);
      expect(u2.replyState, isNull);
      expect(u2.replyTurnId, isNull);
      expect(u3.replyState, LunaReplyState.failed);
      expect(u4.replyState, LunaReplyState.failed);
      final memoryIds = LunaChatStorage.messagesForMemory(
        messages,
      ).map((m) => m.id);
      expect(memoryIds, containsAll(['u1', 'u2']));
      await _drainDiskIo(tester);
    },
  );

  testWidgets(
    'orphan delivered AI bubble heals on startup resume and restores memory indexing',
    (tester) async {
      final temp = Directory.systemTemp.createTempSync('luna_bug2_orphan_');
      LunaChatStorage.storageDirOverride = temp.path;
      addTearDown(() {
        if (temp.existsSync()) temp.deleteSync(recursive: true);
      });
      final card = LunaRustBridge.activeCharacterCard.id;
      final events = <BackgroundInboxEventDto>[];
      LunaRustBridge.listInboxEventsOverrideForTest = () async => [...events];
      LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async =>
          events.removeWhere((e) => ids.contains(e.eventId));
      addTearDown(LunaRustBridge.resetProactiveTestOverrides);

      await tester.runAsync(
        () => seedPrivateHistory(
          LunaChatHistorySnapshot(
            conversations: [
              LunaConversationSummary(
                id: 'chat_1',
                title: '孤儿自愈',
                characterCardId: card,
              ),
            ],
            messagesByConversation: const {
              'chat_1': [
                LunaChatMessage(
                  id: 'u1',
                  sender: LunaMessageSender.user,
                  text: '在吗',
                  sentAtMs: 1000,
                  replyGroupId: 't_orphan',
                  replyState: LunaReplyState.failed,
                ),
                LunaChatMessage(
                  id: 'a1',
                  sender: LunaMessageSender.ai,
                  text: '已投递但残留turnId',
                  sentAtMs: 1500,
                  replyGroupId: 't_orphan',
                  replyTurnId: 't_orphan',
                  replyDeferred: false,
                ),
              ],
            },
            activeConversationId: 'chat_1',
            conversationSeq: 1,
            messageSeq: 2,
          ),
        ),
      );

      final engine = LunaChatEngine();
      addTearDown(engine.dispose);
      await pumpUntilIo(tester, () => engine.historyHydrated);
      var entered = false;
      unawaited(engine.enterRoleChat(card).whenComplete(() => entered = true));
      await pumpUntilIo(tester, () => entered);
      await _drainDiskIo(tester);

      final messages = engine.visibleMessagesForCard(card);
      expect(messages.every((m) => m.replyTurnId == null), isTrue);
      expect(messages.every((m) => m.replyState == null), isTrue);
      expect(
        LunaChatStorage.messagesForMemory(messages).map((m) => m.id),
        containsAll(['u1', 'a1']),
      );

      await _drainDiskIo(tester);
    },
  );

  testWidgets(
    'clearRoleChat during async voice render prevents resurrecting cleared chat and acks stale event',
    (tester) async {
      final temp = Directory.systemTemp.createTempSync('luna_a4_clear_race_');
      LunaChatStorage.storageDirOverride = temp.path;
      addTearDown(() {
        if (temp.existsSync()) temp.deleteSync(recursive: true);
      });
      final card = LunaRustBridge.activeCharacterCard.id;
      final events = <BackgroundInboxEventDto>[];
      LunaRustBridge.listInboxEventsOverrideForTest = () async => [...events];
      LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async =>
          events.removeWhere((e) => ids.contains(e.eventId));
      final prevVoice = LunaVoice.config.value;
      final synthesisStarted = Completer<void>();
      final synthesisGate = Completer<Uint8List>();
      LunaVoice.config.value = _DelayedVoiceConfig(
        onSpeak: () {
          if (!synthesisStarted.isCompleted) synthesisStarted.complete();
          return synthesisGate.future;
        },
      );
      addTearDown(() {
        LunaVoice.config.value = prevVoice;
        LunaRustBridge.resetProactiveTestOverrides();
      });

      await tester.runAsync(
        () => seedPrivateHistory(
          LunaChatHistorySnapshot(
            conversations: [
              LunaConversationSummary(
                id: 'chat_1',
                title: '清空竞态',
                characterCardId: card,
              ),
            ],
            messagesByConversation: const {
              'chat_1': [
                LunaChatMessage(
                  id: 'u1',
                  sender: LunaMessageSender.user,
                  text: '旧消息',
                  sentAtMs: 1000,
                ),
              ],
            },
            activeConversationId: 'chat_1',
            conversationSeq: 1,
            messageSeq: 1,
          ),
        ),
      );

      final engine = LunaChatEngine();
      addTearDown(engine.dispose);
      await pumpUntilIo(tester, () => engine.historyHydrated);
      var entered = false;
      unawaited(engine.enterRoleChat(card).whenComplete(() => entered = true));
      await pumpUntilIo(tester, () => entered);

      final now = clock.now().millisecondsSinceEpoch;
      events.add(
        BackgroundInboxEventDto(
          seq: 1,
          eventId: 'evt_voice_before_clear',
          kind: 'quick_reply',
          cardId: card,
          conversationId: 'chat_1',
          userText: '清空前的快捷回复',
          aiSegments: const ['清空前的语音回复'],
          postImageSegments: const [],
          segmentQuotes: const [],
          typingRhythm: ReplyTypingRhythm.steady,
          voiceRequested: true,
          generatedImageIsSpriteSheet: false,
          createdAtMs: now - 200,
          localOffsetMinutes: 480,
          ok: true,
          errorMessage: '',
        ),
      );

      var synced = false;
      unawaited(engine.syncBackgroundInbox().whenComplete(() => synced = true));
      await pumpUntilIo(tester, () => synthesisStarted.isCompleted);
      var cleared = false;
      unawaited(engine.clearRoleChat(card).whenComplete(() => cleared = true));
      await pumpUntilIo(tester, () => cleared);
      synthesisGate.complete(Uint8List.fromList(const [0, 1, 2, 3]));
      await pumpUntilIo(tester, () => synced);
      await _drainDiskIo(tester);

      expect(engine.conversationForCard(card), isNull);
      expect(events, isEmpty);
    },
  );
}

class _DelayedVoiceConfig extends VoiceConfig {
  _DelayedVoiceConfig({required this.onSpeak})
    : super('https://example.invalid/v1', 'k', 'tts-1', '', const {});

  final Future<Uint8List> Function() onSpeak;

  @override
  Future<Uint8List> speak(
    String card,
    String text, {
    bool original = false,
  }) => onSpeak();
}
