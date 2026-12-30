import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:clock/clock.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show PlatformInt64, PlatformInt64Util;
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/luna_chat_engine.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/luna_chat_list_screen.dart';
import 'package:luna/screens/luna_group_chat_screen.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_group_chats.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_typing_rhythm.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/image_generation.dart';
import 'package:luna/src/rust/api/proactive.dart';
import 'package:luna/src/rust/api/reply_delivery.dart';
import 'package:luna/src/rust/api/stickers.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_group_mention_picker.dart';

import 'support/luna_test_io.dart';

const _oak = 'group_oak';
const _pine = 'group_pine';
const _names = {'lin': '林晚', 'yun': '云', 'yu': '雨', 'xia': '夏'};
const _png =
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jf5YAAAAASUVORK5CYII=';

int get _now => clock.now().millisecondsSinceEpoch;
PlatformInt64 _int64(int value) => PlatformInt64Util.from(value);

GroupMessageDto _row(
  String id,
  int position,
  String text, {
  String? card,
  bool system = false,
  bool mentionsUser = false,
  List<String> mentions = const [],
  List<GroupReactionDto> reactions = const [],
  int photos = 0,
  StickerMediaDto? sticker,
  String? quote,
}) => GroupMessageDto(
  position: _int64(position),
  messageId: id,
  senderName: _names[card] ?? '我',
  senderCardId: card,
  content: text,
  mentionedCardIds: mentions,
  isMentionAll: false,
  isSystemEvent: system,
  mentionsUser: mentionsUser,
  reactions: reactions,
  photoCount: photos,
  sticker: sticker,
  replyToMessageId: quote,
  sentAtMs: _int64(_now),
  localDate: '2026-12-08',
  localOffsetMinutes: 540,
  recalled: false,
);

typedef _Call = ({String group, String turn, String card, int request});

class _GroupApi extends RustLibApi {
  final rows = <String, List<GroupMessageDto>>{};
  final scheduled = <({String group, String user, List<String> merged})>[];
  final scheduledFlags =
      <({String group, String user, bool interruptedMidWave})>[];
  final prepared = <_Call>[];
  final preparedPhotos = <List<ChatImageInput>>[];
  final followupsPrepared = <_Call>[];
  final committed =
      <({String group, String turn, String card, int index, int at})>[];
  final gracefulCommits =
      <({String group, String turn, String card, int index, bool graceful})>[];
  final observations = <({String group, bool flush, int replies})>[];
  final canceled = <int>[];
  final reacted = <({String target, int at})>[];
  var requestSequence = 0;
  bool planReactions = false;
  String? reactionTarget;
  String? lateCard;
  bool hot = false;
  bool singleBubble = false;
  final followupCards = <String>{};
  List<String> Function(String) speakers = (_) => ['lin', 'yun'];
  final independent = <String>{};
  final dependencies = <String, String>{};
  Future<void> Function(_Call)? beforePrepare;
  List<String> Function(String card)? mentions;
  List<GroupReactionDto> Function(GroupMessageDto)? observers;
  GroupSpeakerPlanDto? promoted;
  String? proactiveTyping;
  String? imageTurnText;
  Future<void> Function()? beforeImage;
  final imageRequests =
      <({int request, String card, ChatImageInput? reference})>[];
  final archivedAtCommit = <String, int>{};
  List<GroupMessageDto> history(String id) => rows.putIfAbsent(id, () => []);

  @override
  Future<ProactiveGroupConfigDto> crateApiProactiveLoadProactiveGroupConfig({
    required String groupId,
    required PlatformInt64 nowMs,
    required int localOffsetMinutes,
  }) async => ProactiveGroupConfigDto(
    groupId: groupId,
    enabled: true,
    dailyTargetWaves: 3,
    unreadBackoffLimit: 3,
    consecutiveUnread: 0,
    sentTodayCount: 1,
    pausedForUnread: false,
    typingName: proactiveTyping,
  );

  @override
  Future<List<GroupMessageDto>> crateApiGroupChatLoadGroupMessagesById({
    required String groupId,
    required List<String> messageIds,
  }) async =>
      history(groupId)
          .where((row) => messageIds.contains(row.messageId))
          .toList();

  @override
  Future<GroupUnreadDto> crateApiGroupChatLoadGroupUnread({
    required String groupId,
    String? readThroughMessageId,
  }) async {
    final rows = history(groupId);
    final seen = rows.lastIndexWhere(
      (row) => row.messageId == readThroughMessageId,
    );
    final unread = rows
        .skip(seen + 1)
        .where((row) => row.senderCardId != null && !row.recalled);
    return GroupUnreadDto(
      firstMessageId: unread.firstOrNull?.messageId,
      mentionsUser: unread.any((row) => row.mentionsUser),
    );
  }

  @override
  Future<GroupMessageDto?> crateApiGroupChatLoadPendingGroupTrigger({
    required String groupId,
  }) async => null;

  @override
  Future<GroupMessageDto> crateApiGroupChatPatGroupMember({
    required String groupId,
    required String cardId,
    required int localOffsetMinutes,
  }) async {
    final feed = history(groupId);
    final row = _row(
      'pat-${feed.length + 1}',
      feed.length + 1,
      '你拍了拍“${_names[cardId]}”',
      system: true,
    );
    feed.add(row);
    return row;
  }

  @override
  int crateApiLunaCoreStartLunaRequest() => ++requestSequence;

  @override
  void crateApiLunaCoreCancelLunaRequest({required int id}) => canceled.add(id);

  @override
  Future<void> crateApiGroupChatObserveGroupMemory({
    required String groupId,
    required bool flush,
  }) async {
    observations.add((
      group: groupId,
      flush: flush,
      replies: history(groupId).where((row) => row.senderCardId != null).length,
    ));
  }

  @override
  Future<List<GroupMessageDto>> crateApiGroupChatListGroupMessages({
    required String groupId,
    PlatformInt64? beforePosition,
    required int limit,
  }) async => List.of(history(groupId));

  @override
  Future<void> crateApiGroupChatClearChatGroupHistory({
    required String groupId,
  }) async {
    history(groupId).clear();
  }

  @override
  Future<GroupMessageDto> crateApiGroupChatAppendGroupUserMessage({
    required String groupId,
    required GroupUserMessageInput message,
  }) async {
    final feed = history(groupId);
    final row = _row(
      message.messageId,
      feed.length + 1,
      message.content,
      photos: message.photoCount,
      sticker: message.sticker,
      quote: message.replyToMessageId,
    );
    feed.add(row);
    return row;
  }

  @override
  Future<GroupScheduledTurnDto> crateApiGroupChatScheduleGroupTurn({
    required String groupId,
    required String userMessageId,
    required List<String> mergedUserMessageIds,
    required bool interruptedMidWave,
    required int requestId,
  }) async {
    scheduled.add((
      group: groupId,
      user: userMessageId,
      merged: mergedUserMessageIds,
    ));
    scheduledFlags.add((
      group: groupId,
      user: userMessageId,
      interruptedMidWave: interruptedMidWave,
    ));
    final feed = history(groupId);
    final index = feed.indexWhere((row) => row.messageId == userMessageId);
    final ids = speakers(feed[index].content);
    final reactions = [
      if (planReactions)
        GroupReactionDto(
          cardId: 'xia',
          emoji: '😂',
          messageId: reactionTarget ?? userMessageId,
        ),
    ];
    final user = feed[index];
    return GroupScheduledTurnDto(
      userMessage: user,
      plan: GroupTurnPlanDto(
        turnId: userMessageId,
        userMessageId: userMessageId,
        mode: ids.isEmpty ? GroupTurnMode.reactOnly : GroupTurnMode.respond,
        hot: hot,
        speakers: [
          for (final (i, card) in ids.indexed)
            GroupSpeakerPlanDto(
              cardId: card,
              afterCardId: i == 0 || independent.contains(card)
                  ? null
                  : dependencies[card] ?? ids[i - 1],
              wave: card == lateCard
                  ? GroupReplyWave.later
                  : GroupReplyWave.first,
              notBeforeMs: _int64(_now),
              brief: card == lateCard,
              intent: '接话',
            ),
        ],
        reactions: reactions,
        lateLurker: ids.contains(lateCard) ? lateCard : null,
        aiStickerBudget: 1,
        interruptedMidWave: interruptedMidWave,
        selfFollowup: false,
      ),
    );
  }

  @override
  Future<GroupMessageDto?> crateApiGroupChatApplyGroupReaction({
    required String groupId,
    required String turnId,
    required GroupReactionDto reaction,
    required int requestId,
  }) async {
    final feed = history(groupId);
    final target = reaction.messageId!;
    final index = feed.indexWhere((row) => row.messageId == target);
    final previous = feed[index];
    reacted.add((target: target, at: _now));
    return feed[index] = _row(
      target,
      previous.position.toInt(),
      previous.content,
      card: previous.senderCardId,
      reactions: [reaction],
      photos: previous.photoCount,
      quote: previous.replyToMessageId,
    );
  }

  @override
  Future<GroupPreparedReplyDto> crateApiGroupChatPrepareGroupReply({
    required String groupId,
    required String turnId,
    required String cardId,
    required List<ChatImageInput> currentPhotos,
    required int requestId,
  }) async {
    final call = (
      group: groupId,
      turn: turnId,
      card: cardId,
      request: requestId,
    );
    prepared.add(call);
    preparedPhotos.add(currentPhotos);
    await beforePrepare?.call(call);
    final image = _hasImage(groupId, turnId, cardId);
    return GroupPreparedReplyDto(
      status: GroupReplyStatus.sent,
      messages: [
        for (
          var index = 0;
          index <
              (image
                  ? 3
                  : cardId == 'lin' && !singleBubble
                  ? 2
                  : 1);
          index++
        )
          _replyRow(groupId, turnId, cardId, index, 0),
      ],
      nextMessageIndex: 0,
      completed: false,
      attention: ReplyAttention.engaged,
      rhythm: ReplyTypingRhythm.steady,
      followup: followupCards.contains(cardId),
      image: image
          ? const GroupReplyImageDto(
              messageIndex: 1,
              directive: ImageGenDirectiveDto(
                prompt: 'warm blue poster',
                isGif: false,
                useImg2Img: true,
              ),
            )
          : null,
    );
  }

  @override
  Future<GroupPreparedReplyDto> crateApiGroupChatPrepareGroupFollowup({
    required String groupId,
    required String turnId,
    required String cardId,
    required int requestId,
  }) async {
    final call = (
      group: groupId,
      turn: turnId,
      card: cardId,
      request: requestId,
    );
    followupsPrepared.add(call);
    await beforePrepare?.call(call);
    final followupTurnId = '$turnId:followup';
    return GroupPreparedReplyDto(
      status: GroupReplyStatus.sent,
      messages: [_replyRow(groupId, followupTurnId, cardId, 0, 0)],
      nextMessageIndex: 0,
      completed: false,
      attention: ReplyAttention.engaged,
      rhythm: ReplyTypingRhythm.steady,
      followup: false,
    );
  }

  bool _hasImage(String group, String turn, String card) =>
      card == 'lin' &&
      history(group)
          .any((row) => row.messageId == turn && row.content == imageTurnText);

  GroupMessageDto _replyRow(
    String group,
    String turn,
    String card,
    int index,
    int position,
  ) {
    final media = _hasImage(group, turn, card);
    return _row(
      '$turn-$card-$index',
      position,
      media ? ['先给你看', '', '改成蓝色啦'][index] : '接着说这一句',
      card: card,
      photos: media && index == 1 ? 1 : 0,
      quote: media && index == 1 ? turn : null,
      mentions: mentions?.call(card) ?? const [],
    );
  }

  @override
  Future<GeneratedImageResultDto?>
  crateApiImageGenerationGenerateLunaImageCancellable({
    required String prompt,
    required bool isGif,
    ChatImageInput? referenceImage,
    required String cardId,
    required int requestId,
  }) async {
    imageRequests.add((
      request: requestId,
      card: cardId,
      reference: referenceImage,
    ));
    await beforeImage?.call();
    return const GeneratedImageResultDto(
      ok: true,
      statusCode: 200,
      latencyMs: 100,
      mimeType: 'image/png',
      base64Data: _png,
      savedPath: null,
      isSpriteSheetForGif: false,
      errorMessage: '',
      usedModel: 'fixture',
    );
  }

  @override
  Future<GroupReplyResultDto> crateApiGroupChatDeliverGroupReply({
    required String groupId,
    required String turnId,
    required String cardId,
    required int messageIndex,
    required bool imageSaved,
    required bool graceful,
    required int requestId,
  }) async {
    committed.add((
      group: groupId,
      turn: turnId,
      card: cardId,
      index: messageIndex,
      at: _now,
    ));
    gracefulCommits.add((
      group: groupId,
      turn: turnId,
      card: cardId,
      index: messageIndex,
      graceful: graceful,
    ));
    final feed = history(groupId);
    final row = _replyRow(
      groupId,
      turnId,
      cardId,
      messageIndex,
      feed.length + 1,
    );
    if (row.photoCount != 0) {
      if (!imageSaved) {
        return const GroupReplyResultDto(
          status: GroupReplyStatus.failed,
          messages: [],
          observerReactions: [],
        );
      }
      archivedAtCommit[row.messageId] = (await LunaChatStorage.loadGroupPhotos(
        groupId,
        row.messageId,
      )).length;
    }
    feed.add(row);
    return GroupReplyResultDto(
      status: GroupReplyStatus.sent,
      messages: [row],
      observerReactions: observers?.call(row) ?? [],
    );
  }

  @override
  Future<GroupSpeakerPlanDto?> crateApiGroupChatNextGroupMentionSpeaker({
    required String groupId,
    required String turnId,
    required String cardId,
    required int requestId,
  }) async => promoted;

  @override
  PlatformInt64 crateApiReplyDeliveryReplyReadingMs({
    required ReplyAttention attention,
    required int characters,
    required int photos,
  }) => _int64(LunaLocalCadence.readingMs(attention, characters, photos));

  @override
  List<ReplyDeliveryTiming> crateApiReplyDeliveryPlanReplyDelivery({
    required List<ReplyDeliveryBubble> bubbles,
    required ReplyAttention attention,
    required ReplyTypingRhythm rhythm,
    required PlatformInt64 readyToTypeMs,
    required PlatformInt64 resultReadyMs,
    required PlatformInt64 notBeforeMs,
    required bool creditRequestTime,
  }) => LunaLocalCadence.plan(
    bubbles: bubbles,
    attention: attention,
    rhythm: rhythm,
    readyToTypeMs: readyToTypeMs.toInt(),
    resultReadyMs: resultReadyMs.toInt(),
    notBeforeMs: notBeforeMs.toInt(),
    creditRequestTime: creditRequestTime,
  );

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

Future<void> _open(
  WidgetTester tester,
  LunaGroupChats chats,
  String group,
) async {
  chats.updateDetails(
    GroupDetailsDto(
      group: GroupSummaryDto(
        groupId: group,
        name: group,
        announcement: '',
        userGroupNickname: '',
        createdAtMs: _int64(_now),
        updatedAtMs: _int64(_now),
        memberCount: _names.length,
      ),
      members: [
        for (final name in _names.entries)
          GroupMemberDto(
            cardId: name.key,
            nickname: name.value,
            roleSummary: '',
            joinedAtMs: _int64(_now),
          ),
      ],
      effectiveUserName: '你',
    ),
  );
  unawaited(chats.open(group));
  await pumpUntilIo(tester, () => chats.isReady(group));
}

Future<void> _send(
  WidgetTester tester,
  LunaGroupChats chats,
  String id,
  String text, {
  List<LunaPickedPhoto> photos = const [],
}) async {
  bool? submitted;
  unawaited(
    chats
        .send(id, LunaOutgoingMessage(text: text, photos: photos))
        .then((sent) => submitted = sent),
  );
  await pumpUntilIo(tester, () => submitted != null);
  expect(submitted, isTrue);
}

Future<void> _advance(
  WidgetTester tester,
  bool Function() ready, {
  int limit = 15000,
}) async {
  for (var elapsed = 0; elapsed < limit && !ready(); elapsed += 100) {
    await tester.pump(const Duration(milliseconds: 100));
  }
  expect(
    ready(),
    isTrue,
    reason: 'Group delivery did not reach the expected phase',
  );
}

Future<List<LunaChatMessage>> _snapshot(
  WidgetTester tester,
  String group,
) async {
  List<LunaChatMessage>? stored;
  unawaited(
    LunaGroupBridge.loadCachedMessages(group).then((value) => stored = value),
  );
  await pumpUntilIo(tester, () => stored != null);
  bool mediaWritten = false;
  unawaited(
    LunaChatStorage.waitForMediaWritesForTest().then(
      (_) => mediaWritten = true,
    ),
  );
  await pumpUntilIo(tester, () => mediaWritten);
  return stored!;
}

void main() {
  late LunaGroupChats chats;
  late _GroupApi api;
  late Directory root;

  setUp(() {
    root = Directory.systemTemp.createTempSync('luna_g3_dispatch_');
    LunaChatStorage.storageDirOverride = root.path;
    api = _GroupApi();
    chats = LunaGroupChats(LunaComposerDrafts());
    final resetNative = LunaRustBridge.useMockMemoryApi(api);
    addTearDown(() async {
      chats.dispose();
      resetNative();
      LunaChatStorage.resetForTest();
      await root.delete(recursive: true);
    });
  });

  testWidgets(
    'sending everyone mentions keeps one feed with the keyboard open',
    (tester) async {
      tester.view.physicalSize = const Size(411, 923);
      tester.view.devicePixelRatio = 1;
      tester.view.viewInsets = const FakeViewPadding(bottom: 310);
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      addTearDown(tester.view.resetViewInsets);
      api.speakers = (_) => [];
      await _open(tester, chats, _oak);
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: LunaGroupChatScreen(
            details: chats.detailsFor(_oak)!,
            groups: chats,
          ),
        ),
      );
      await tester.pumpAndSettle();
      final feed = find.byKey(LunaChatFeed.feedListKey);
      final scrollable = find.descendant(
        of: feed,
        matching: find.byType(Scrollable),
      );
      final initial = tester.state<ScrollableState>(scrollable);
      final controller = tester.widget<CustomScrollView>(feed).controller!;
      final field = find.byType(TextField);
      await tester.showKeyboard(field);

      for (var i = 0; i < 4; i++) {
        await tester.enterText(field, '@');
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(LunaGroupMentionPicker.everyoneKey));
        await tester.pump(const Duration(milliseconds: 16));
        await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
        final positions = <Offset>[];
        for (var frame = 0; frame < 24; frame++) {
          await tester.pump(const Duration(milliseconds: 16));
          expect(tester.takeException(), isNull);
          expect(find.byType(ErrorWidget), findsNothing);
          expect(tester.state<ScrollableState>(scrollable), same(initial));
          expect(controller.positions, hasLength(1));
          expect(tester.testTextInput.isVisible, isTrue);
          if (api.history(_oak).length > i) {
            final sent = find.byKey(
              LunaChatFeed.userBubbleKey(api.history(_oak)[i].messageId),
            );
            if (sent.evaluate().isNotEmpty) {
              positions.add(tester.getBottomRight(sent));
            }
          }
        }
        expect(positions.length, greaterThan(2));
        for (final point in positions) {
          expect(point.dx, closeTo(positions.last.dx, .5));
        }
        expect(
          positions.first.dy,
          greaterThan(positions.last.dy + 20),
          reason: 'send $i: $positions',
        );
        expect(api.history(_oak), hasLength(i + 1));
        expect(chats.lastLocalSendFor(_oak), api.history(_oak).last.messageId);
        expect(api.history(_oak).last.content, '@所有人');
        expect(
          find.byKey(
            LunaChatFeed.userBubbleKey(api.history(_oak).last.messageId),
          ),
          findsOneWidget,
        );
      }
      await _advance(tester, () => api.scheduled.isNotEmpty);
      await pumpUntilIo(tester, () => api.observations.isNotEmpty);
      await _snapshot(tester, _oak);
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets('the draft prefix uses the current accent on both surfaces', (
    tester,
  ) async {
    final saved = LunaRustBridge.appearanceConfig.value;
    addTearDown(() => LunaRustBridge.appearanceConfig.value = saved);
    for (final (canvas, accent) in [
      (const Color(LunaColors.warmIvoryArgb), const Color(0xFF84E3B0)),
      (LunaColors.pureBlack, const Color(0xFF609DFB)),
    ]) {
      LunaRustBridge.appearanceConfig.value = saved.copyWith(
        accentColor: accent.toARGB32(),
        settingsBgColor: canvas.toARGB32(),
        settingsBgImagePath: '',
        customColorMask: LunaCustomColorBit.accent | LunaCustomColorBit.homeBg,
      );
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: LunaChatListScreen(
            conversations: const [],
            conversationPreview: (_) => (message: null, lastAtMs: null),
            draftPreviewFor: (_) => '未发出的草稿',
            onOpenRole: (_) {},
            onCreateRole: () {},
            onTogglePinRole: (_) {},
            onClearRoleChat: (_) async {},
            onDeleteRole: (_) async {},
          ),
        ),
      );
      await tester.pumpAndSettle();
      final row = find.byWidgetPredicate(
        (widget) =>
            widget is Text && widget.textSpan?.toPlainText() == '[草稿] 未发出的草稿',
      );
      final TextSpan span = tester.widget<Text>(row).textSpan! as TextSpan;
      expect(
        (span.children!.first as TextSpan).style!.color,
        LunaColors.accentOnFill(accent, canvas),
      );
    }
  });

  testWidgets(
    'group proactive inbox preserves unread mention and deduplicates takeover',
    (tester) async {
      final first = _row('old', 1, '之前聊过', card: 'lin');
      api.history(_oak).add(first);
      final engine = LunaChatEngine();
      addTearDown(engine.dispose);
      final groups = engine.groupChats;
      await _open(tester, groups, _oak);
      groups.close(_oak);

      final mention = _row(
        'p-one',
        2,
        '@你 看看',
        card: 'lin',
        mentionsUser: true,
      );
      final regular = _row('p-two', 3, '刚好看到', card: 'yun');
      final followup = _row('p-three', 4, '我也来了', card: 'yu');
      api.history(_oak).addAll([mention, regular]);
      BackgroundInboxEventDto event(GroupMessageDto row, [String? suffix]) =>
          BackgroundInboxEventDto(
            seq: row.position,
            eventId: 'event-${row.messageId}${suffix ?? ''}',
            kind: 'group_proactive',
            cardId: row.senderCardId!,
            conversationId: _oak,
            aiSegments: const [],
            postImageSegments: const [],
            segmentQuotes: const [],
            typingRhythm: ReplyTypingRhythm.steady,
            generatedImageIsSpriteSheet: false,
            createdAtMs: row.sentAtMs,
            localOffsetMinutes: 540,
            ok: true,
            errorMessage: '',
            groupMessage: row,
          );
      final one = event(mention);
      final two = event(regular);
      var inbox = [one, one, two];
      final acked = <String>[];
      LunaRustBridge.listInboxEventsOverrideForTest = () async => inbox;
      LunaRustBridge.ackInboxEventsOverrideForTest = (ids) async =>
          acked.addAll(ids);
      addTearDown(LunaRustBridge.resetProactiveTestOverrides);
      Future<void> sync() async {
        var done = false;
        unawaited(engine.syncBackgroundInbox().then((_) => done = true));
        await pumpUntilIo(tester, () => done);
      }

      await sync();
      expect(acked, [one.eventId, two.eventId]);
      expect(engine.conversations, isEmpty);
      expect(groups.entries.single.latest?.messageId, regular.messageId);
      expect(groups.entries.single.hasUnreadMention, isTrue);
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: LunaChatListScreen(
            conversations: const [],
            conversationPreview: (_) => (message: null, lastAtMs: null),
            draftPreviewFor: (_) => null,
            onOpenRole: (_) {},
            onCreateRole: () {},
            onTogglePinRole: (_) {},
            onClearRoleChat: (_) async {},
            onDeleteRole: (_) async {},
            groups: groups.entries,
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('[有人@我] 云: 刚好看到', findRichText: true), findsOneWidget);

      await _open(tester, groups, _oak);
      expect(groups.entryUnreadMessageFor(_oak), mention.messageId);
      expect(groups.entries.single.hasUnreadMention, isFalse);
      api.proactiveTyping = '雨';
      await groups.refreshProactiveTyping(_oak);
      expect(groups.typingTextFor(_oak), '雨 正在输入');
      api.history(_oak).add(followup);
      inbox = [one, event(regular, '-replayed'), event(followup)];
      await sync();
      final messages = groups.messagesFor(_oak);
      expect(messages.map((message) => message.id), [
        'old',
        'p-one',
        'p-two',
        'p-three',
      ]);
      expect(
        (await _snapshot(tester, _oak)).map((message) => message.id),
        messages.map((message) => message.id),
      );
      expect(groups.entries.single.hasUnread, isFalse);
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: Scaffold(
            body: LunaChatFeed(
              conversationId: _oak,
              messages: messages,
              firstUnreadMessageId: groups.entryUnreadMessageFor(_oak),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      final marker = tester.getRect(find.text('以下为新消息'));
      expect(
        marker.bottom,
        lessThanOrEqualTo(
          tester
              .getRect(find.byKey(LunaChatFeed.aiBubbleKey(mention.messageId)))
              .top,
        ),
      );
      expect(
        marker.top,
        greaterThan(
          tester
              .getRect(find.byKey(LunaChatFeed.aiBubbleKey(first.messageId)))
              .bottom,
        ),
      );
      groups.close(_oak);
      expect(groups.entryUnreadMessageFor(_oak), isNull);
      expect(groups.typingTextFor(_oak), isNull);
    },
  );

  for (final (hot, independent, singleBubble) in [
    (true, true, true),
    (true, true, false),
    (true, false, true),
    (false, true, true),
  ]) {
    testWidgets(
      'short group replies with hot=$hot, independent=$independent, singleBubble=$singleBubble',
      (tester) async {
        api.hot = hot;
        api.singleBubble = singleBubble;
        if (independent) api.independent.add('yun');
        await _open(tester, chats, _oak);
        await _send(tester, chats, _oak, '这也太离谱了，笑死！！');
        await _advance(tester, () => api.committed.length == 2);
        expect(api.committed[1].card, isNot(api.committed.first.card));
        final gap = api.committed[1].at - api.committed.first.at;
        // The fake clock advances in 100 ms steps.
        if (hot && independent) {
          expect(gap, inInclusiveRange(450, 950));
        } else {
          expect(gap, greaterThanOrEqualTo(1200));
        }
        final replies = singleBubble ? 2 : 3;
        await _advance(tester, () => api.committed.length == replies);
        expect(await _snapshot(tester, _oak), hasLength(1 + replies));
      },
    );
  }

  testWidgets('one merged plan delivers its chain off-route and sets unread', (
    tester,
  ) async {
    await _open(tester, chats, _oak);
    api.planReactions = true;
    final observedTyping = <String?>{};
    List<(String, int)>? firstRoleCommits;
    chats.addListener(() => observedTyping.add(chats.typingTextFor(_oak)));
    api.beforePrepare = (call) async {
      if (call.card == 'yun') {
        firstRoleCommits = api.committed
            .map((item) => (item.card, item.index))
            .toList();
      }
    };
    await _send(tester, chats, _oak, '第一句');
    await tester.pump(const Duration(seconds: 1));
    await _send(tester, chats, _oak, '第二句');
    final (first, second) = (api.history(_oak).first, api.history(_oak).last);
    await tester.pump(const Duration(milliseconds: 1800));
    chats.noteComposerEdit(_oak);
    await tester.pump(const Duration(milliseconds: 1499));
    expect(api.scheduled, isEmpty);
    await tester.pump(const Duration(milliseconds: 1));
    expect(api.scheduled.single.merged, [first.messageId]);
    expect(api.scheduled.single.user, second.messageId);
    final scheduledAt = _now;
    expect(chats.messagesFor(_oak).last.groupReactions, isEmpty);

    chats.close(_oak);
    await _advance(tester, () => api.committed.length == 3);
    await _advance(tester, () => api.reacted.isNotEmpty);
    expect(api.reacted.single.target, second.messageId);
    expect(api.reacted.single.at - scheduledAt, inInclusiveRange(2000, 6100));
    expect(firstRoleCommits, [('lin', 0), ('lin', 1)]);
    expect(
      api.committed.last.at - api.committed[1].at,
      greaterThanOrEqualTo(1200),
    );
    expect(observedTyping, contains('林晚等2人正在输入'));
    expect(chats.typingTextFor(_oak), isNull);
    expect(chats.entries.single.latest?.senderName, '云');
    expect(chats.entries.single.hasUnread, isTrue);
    final saved = await _snapshot(tester, _oak);
    expect(saved.where((message) => !message.isUser).length, 3);
    expect(saved[1].groupReactions, {'xia': '😂'});
    await pumpUntilIo(tester, () => api.observations.length == 2);
    expect(api.observations, [
      (group: _oak, flush: true, replies: 0),
      (group: _oak, flush: true, replies: 3),
    ]);
  });

  void stubMedia(WidgetTester tester, File generated) {
    const channel = MethodChannel('com.luna.luna/media');
    final messenger = tester.binding.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(
      channel,
      (call) async => switch (call.method) {
        'encodePhotoForVision' => {'mimeType': 'image/png', 'base64': _png},
        'saveGeneratedMedia' => {
          'path': generated.path,
          'name': 'generated.png',
        },
        _ => null,
      },
    );
    addTearDown(() => messenger.setMockMethodCallHandler(channel, null));
  }

  testWidgets(
    'group image keeps its authored position and recovers from the per-message archive',
    (tester) async {
      await _open(tester, chats, _oak);
      api.imageTurnText = '把照片改成蓝色';
      final generated = File('${root.path}/generated.png')
        ..writeAsBytesSync(base64Decode(_png));
      final reference = File('${root.path}/reference.png')
        ..writeAsBytesSync(base64Decode(_png));
      stubMedia(tester, generated);
      final inFlight = Completer<void>();
      api.beforeImage = () => inFlight.future;
      await _send(
        tester,
        chats,
        _oak,
        api.imageTurnText!,
        photos: [LunaPickedPhoto(path: reference.path, name: 'reference.png')],
      );
      await _advance(tester, () => api.imageRequests.isNotEmpty);
      final imageRequest = api.imageRequests.single;
      expect(imageRequest.card, 'lin');
      expect(imageRequest.reference?.base64Data, _png);
      expect(chats.messagesFor(_oak).last.text, '先给你看');
      await tester.pump(const Duration(seconds: 8));
      expect(api.committed.map((row) => row.index), [0]);
      inFlight.complete();
      await tester.pump(const Duration(seconds: 1));
      await pumpUntilIo(tester, () => chats.messagesFor(_oak).length >= 3);
      final picture = chats.messagesFor(_oak).last;
      expect(api.archivedAtCommit[picture.id], 1);
      expect(picture.replyToMessageId, chats.messagesFor(_oak).first.id);
      expect(picture.photos.single.path, contains(picture.id));
      final posted = api.committed.last.at;
      await _advance(tester, () => api.committed.length == 4);
      expect(api.committed[2].at - posted, greaterThan(0));
      expect(chats.messagesFor(_oak).map((message) => message.text), [
        '把照片改成蓝色',
        '先给你看',
        '',
        '改成蓝色啦',
        '接着说这一句',
      ]);
      await _snapshot(tester, _oak);
      final restored = await tester.runAsync(() async {
        await LunaChatStorage.clearGroupMessages(_oak);
        return LunaGroupBridge.syncMessages(_oak);
      });
      final restoredPhoto = restored!.firstWhere(
        (item) => item.id == picture.id,
      );
      expect(restoredPhoto.replyToMessageId, picture.replyToMessageId);
      expect(restoredPhoto.photos, picture.photos);
      expect(File(restoredPhoto.photos.single.path).existsSync(), isTrue);
    },
  );

  testWidgets(
    'a new group send cancels a pending image and its post-image bubble',
    (tester) async {
      await _open(tester, chats, _oak);
      api.imageTurnText = '把照片改成蓝色';
      api.speakers = (text) => text == api.imageTurnText ? ['lin'] : ['yun'];
      final reference = File('${root.path}/reference.png')
        ..writeAsBytesSync(base64Decode(_png));
      stubMedia(tester, reference);
      final inFlight = Completer<void>();
      api.beforeImage = () => inFlight.future;
      await _send(
        tester,
        chats,
        _oak,
        api.imageTurnText!,
        photos: [LunaPickedPhoto(path: reference.path, name: 'reference.png')],
      );
      await _advance(tester, () => api.imageRequests.isNotEmpty);
      final first = api.committed.single;
      await _send(tester, chats, _oak, '先换个话题');
      expect(api.canceled, contains(api.imageRequests.single.request));
      inFlight.complete();
      await _advance(tester, () => api.committed.length == 2);
      expect(api.committed.where((row) => row.turn == first.turn), [first]);
      expect(
        chats.messagesFor(_oak).where((row) => !row.isUser && row.hasPhotos),
        isEmpty,
      );
      await _snapshot(tester, _oak);
    },
  );

  testWidgets(
    'a failed image reports its error and stops only the image speaker',
    (tester) async {
      await _open(tester, chats, _oak);
      api.imageTurnText = '把照片改成蓝色';
      String? failure;
      unawaited(
        chats.open(_oak, onImageFailure: (message) => failure = message),
      );
      final reference = File('${root.path}/reference.png')
        ..writeAsBytesSync(base64Decode(_png));
      stubMedia(tester, File('${root.path}/missing-generated.png'));
      await _send(
        tester,
        chats,
        _oak,
        api.imageTurnText!,
        photos: [LunaPickedPhoto(path: reference.path, name: 'reference.png')],
      );
      await _advance(tester, () => api.imageRequests.isNotEmpty);
      await tester.pump(const Duration(seconds: 4));
      await pumpUntilIo(tester, () => failure != null);
      expect(failure, '无法保存到群聊');
      await _advance(tester, () => api.committed.length == 3);
      expect(api.committed.map((item) => (item.card, item.index)), [
        ('lin', 0),
        ('lin', 1),
        ('yun', 0),
      ]);
      expect(
        chats.messagesFor(_oak).where((row) => !row.isUser && row.hasPhotos),
        isEmpty,
      );
      await _snapshot(tester, _oak);
    },
  );

  testWidgets(
    'interjection cancels a request and an undelivered segment, then skips a failed role',
    (tester) async {
      await _open(tester, chats, _oak);
      api.speakers = (text) => switch (text) {
        '请等一下' => ['lin'],
        '换个话题' => ['lin', 'yu'],
        _ => ['yun'],
      };
      final inFlight = Completer<void>();
      api.beforePrepare = (call) async {
        final anchor = api
            .history(call.group)
            .firstWhere((row) => row.messageId == call.turn);
        if (anchor.content == '请等一下') await inFlight.future;
        if (call.card == 'yu') throw StateError('fixture 429');
      };

      await _send(tester, chats, _oak, '请等一下');
      await _advance(tester, () => api.prepared.length == 1);
      final first = api.prepared.single;
      final epoch = chats.turnEpochFor(_oak);
      expect(chats.typingTextFor(_oak), '林晚 正在输入');
      chats.noteComposerEdit(_oak);
      expect(chats.turnEpochFor(_oak), epoch);
      expect(api.canceled, isNot(contains(first.request)));

      await _send(tester, chats, _oak, '换个话题');
      expect(chats.turnEpochFor(_oak), epoch + 1);
      expect(api.canceled, contains(first.request));
      expect(chats.typingTextFor(_oak), isNull);
      inFlight.complete();
      await _advance(tester, () => api.committed.isNotEmpty);
      final partial = api.committed.single;
      expect(partial.turn, isNot(first.turn));
      expect(partial.index, 0);

      api.speakers = (_) => ['yu', 'yun'];
      await _send(tester, chats, _oak, '我先说一句');
      expect(chats.turnEpochFor(_oak), epoch + 2);
      await _advance(tester, () => api.committed.length == 2);
      expect(api.committed.map((item) => (item.card, item.index)), [
        ('lin', 0),
        ('yun', 0),
      ]);
      expect(api.prepared.last.card, 'yun');
      expect(chats.typingTextFor(_oak), isNull);
      expect(
        (await _snapshot(tester, _oak)).map((message) => message.id),
        contains('${partial.turn}-lin-0'),
      );
    },
  );

  testWidgets('pat replaces the active epoch and cools down for five seconds', (
    tester,
  ) async {
    await _open(tester, chats, _oak);
    api.speakers = (_) => ['lin'];
    final blocked = Completer<void>();
    api.beforePrepare = (call) async {
      if (!call.turn.startsWith('pat-')) await blocked.future;
    };
    await _send(tester, chats, _oak, '还在生成');
    await _advance(tester, () => api.prepared.isNotEmpty);
    final original = api.prepared.single;
    final epoch = chats.turnEpochFor(_oak);
    final pat = chats.pat(_oak, 'lin');
    expect(pat, isNotNull);
    await pat;
    expect(chats.pat(_oak, 'lin'), isNull);
    expect(chats.turnEpochFor(_oak), epoch + 1);
    expect(api.canceled, contains(original.request));
    expect(chats.messagesFor(_oak).last.isSystemEvent, isTrue);
    expect(chats.messagesFor(_oak).last.isUser, isFalse);
    blocked.complete();
    await tester.pump(const Duration(milliseconds: 620));
    expect(api.scheduled.last.user, startsWith('pat-'));
    expect(api.scheduled.last.merged, isEmpty);
    await _advance(tester, () => api.committed.length == 2);
    expect(api.committed.every((row) => row.turn.startsWith('pat-')), isTrue);
    await _snapshot(tester, _oak);
    await tester.pump(const Duration(seconds: 5));
    final secondPat = chats.pat(_oak, 'yun');
    expect(secondPat, isNotNull);
    await secondPat;
    expect(chats.messagesFor(_oak).last.isSystemEvent, isTrue);
    await _advance(tester, () => api.committed.length == 4);
    await _snapshot(tester, _oak);
  });

  testWidgets(
    'promotion runs an awake mention next and reactions reach an AI row',
    (tester) async {
      await _open(tester, chats, _oak);
      api.speakers = (_) => ['lin', 'yun'];
      api.mentions = (card) => card == 'lin' ? ['yu'] : [];
      api.promoted = GroupSpeakerPlanDto(
        cardId: 'yu',
        afterCardId: 'lin',
        wave: GroupReplyWave.first,
        notBeforeMs: _int64(_now),
        brief: true,
        intent: '接自己的点名',
      );
      await _send(tester, chats, _oak, '来接梗');
      await _advance(tester, () => api.committed.length == 4, limit: 25000);
      expect(api.prepared.map((item) => item.card), ['lin', 'yu', 'yun']);
      final oldAi = api.history(_oak).last.messageId;
      api.planReactions = true;
      api.reactionTarget = oldAi;
      api.speakers = (_) => [];
      await _send(tester, chats, _oak, '正好说到上一句');
      await _advance(tester, () => api.reacted.isNotEmpty);
      expect(api.reacted.single.target, oldAi);
      expect(
        chats
            .messagesFor(_oak)
            .firstWhere((row) => row.id == oldAi)
            .groupReactions,
        {'xia': '😂'},
      );
      expect(chats.messagesFor(_oak).last.groupReactions, isEmpty);
      await _snapshot(tester, _oak);
    },
  );

  testWidgets(
    'independent speakers overlap and land while a dependent reads the full prior reply',
    (tester) async {
      await _open(tester, chats, _oak);
      api.speakers = (_) => ['lin', 'yun', 'yu'];
      api.independent.add('yun');
      api.dependencies['yu'] = 'lin';
      final first = Completer<void>();
      final peer = Completer<void>();
      List<int>? preceding;
      api.beforePrepare = (call) async {
        switch (call.card) {
          case 'lin':
            await first.future;
          case 'yun':
            await peer.future;
          case 'yu':
            preceding = api.committed
                .where((item) => item.card == 'lin')
                .map((item) => item.index)
                .toList();
        }
      };
      await _send(tester, chats, _oak, '看看这个梗');
      await _advance(tester, () => api.prepared.length == 2);
      expect(api.prepared.map((call) => call.card), ['lin', 'yun']);
      expect(chats.typingTextFor(_oak), '林晚等2人正在输入');
      first.complete();
      await _advance(tester, () => api.committed.length == 3);
      expect(api.prepared.map((call) => call.card), ['lin', 'yun', 'yu']);
      expect(preceding, [0, 1]);
      peer.complete();
      await _advance(tester, () => api.committed.length == 4);
      expect(api.committed.map((item) => (item.card, item.index)), [
        ('lin', 0),
        ('lin', 1),
        ('yu', 0),
        ('yun', 0),
      ]);
      expect(chats.typingTextFor(_oak), isNull);
      await _snapshot(tester, _oak);
    },
  );

  testWidgets(
    'new epoch cancels both independent requests and hides both typers',
    (tester) async {
      await _open(tester, chats, _oak);
      api.speakers = (text) => text == '热聊' ? ['lin', 'yun'] : ['yu'];
      api.independent.add('yun');
      final blocked = Completer<void>();
      api.beforePrepare = (call) async {
        if (call.card != 'yu') await blocked.future;
      };
      await _send(tester, chats, _oak, '热聊');
      await _advance(tester, () => api.prepared.length == 2);
      expect(chats.typingTextFor(_oak), '林晚等2人正在输入');
      await _send(tester, chats, _oak, '等等');
      expect(
        api.canceled,
        containsAll(api.prepared.map((call) => call.request)),
      );
      expect(chats.typingTextFor(_oak), isNull);
      blocked.complete();
      await _advance(tester, () => api.committed.isNotEmpty);
      expect(api.committed.single.card, 'yu');
      await _snapshot(tester, _oak);
    },
  );

  testWidgets(
    'observer reaction waits after the AI bubble and cancels with its turn',
    (tester) async {
      await _open(tester, chats, _oak);
      api.speakers = (_) => ['yun'];
      api.observers = (row) => [
        GroupReactionDto(cardId: 'xia', emoji: '😂', messageId: row.messageId),
      ];
      await _send(tester, chats, _oak, '这一句好笑');
      await _advance(tester, () => api.committed.length == 1);
      final first = api.history(_oak).last.messageId;
      await tester.pump(const Duration(milliseconds: 2900));
      expect(api.reacted, isEmpty);
      await _advance(tester, () => api.reacted.isNotEmpty, limit: 5300);
      expect(api.reacted.single.target, first);
      expect(
        api.reacted.single.at - api.committed.single.at,
        inInclusiveRange(3000, 8100),
      );
      expect(chats.messagesFor(_oak).last.groupReactions, {'xia': '😂'});

      await _send(tester, chats, _oak, '还有一句');
      await _advance(tester, () => api.committed.length == 2);
      api.speakers = (_) => [];
      await _send(tester, chats, _oak, '换个话题');
      await tester.pump(const Duration(seconds: 9));
      expect(api.reacted.map((event) => event.target), [first]);
      await _snapshot(tester, _oak);
    },
  );

  testWidgets(
    'late lurker starts within 12 to 35 seconds of finishing the main wave',
    (tester) async {
      await _open(tester, chats, _oak);
      api.lateCard = 'yu';
      api.speakers = (_) => ['yun', 'yu'];
      int? lateStarted;
      api.beforePrepare = (call) async {
        if (call.card == 'yu') lateStarted = _now;
      };
      await _send(tester, chats, _oak, '隔一会儿再接梗');
      await _advance(tester, () => api.committed.length == 1);
      final lastWave = api.committed.single.at;
      await pumpUntilIo(tester, () => api.observations.isNotEmpty);
      await _snapshot(tester, _oak);
      await _advance(tester, () => lateStarted != null, limit: 36000);
      expect(lateStarted! - lastWave, inInclusiveRange(12000, 35200));
      await _advance(tester, () => api.committed.length == 2);
      await _snapshot(tester, _oak);
    },
  );

  testWidgets(
    'late replies wait for foreground and clearing another group cancels only its own epoch',
    (tester) async {
      await _open(tester, chats, _oak);
      api.lateCard = 'yu';
      api.speakers = (_) => ['yun', 'yu'];
      await _send(tester, chats, _oak, '橡树');
      await _advance(tester, () => api.committed.length == 1);
      await pumpUntilIo(tester, () => api.observations.isNotEmpty);
      expect(api.observations.single, (group: _oak, flush: false, replies: 1));
      chats.close(_oak);
      await _snapshot(tester, _oak);

      await _open(tester, chats, _pine);
      await _send(tester, chats, _pine, '松树');
      await _advance(tester, () => api.committed.length == 2);
      final pineEpoch = chats.turnEpochFor(_pine);
      await _snapshot(tester, _pine);
      bool cleared = false;
      unawaited(chats.clear(_pine).then((_) => cleared = true));
      await pumpUntilIo(tester, () => cleared);
      expect(chats.turnEpochFor(_pine), pineEpoch + 1);
      chats.setForeground(false);
      await tester.pump(const Duration(seconds: 91));
      expect(api.prepared.map((call) => (call.group, call.card)), [
        (_oak, 'yun'),
        (_pine, 'yun'),
      ]);

      chats.setForeground(true);
      await _advance(tester, () => api.committed.length == 3);
      expect((api.committed.last.group, api.committed.last.card), (_oak, 'yu'));
      expect(
        api.committed.last.at - api.committed.first.at,
        greaterThanOrEqualTo(30000),
      );
      final oak = chats.entries.singleWhere(
        (entry) => entry.details.group.groupId == _oak,
      );
      expect(oak.hasUnread, isTrue);
      expect(chats.messagesFor(_pine), isEmpty);
      expect(api.history(_pine), isEmpty);
      await _snapshot(tester, _oak);
      var pinned = false;
      unawaited(chats.togglePin(_oak).then((_) => pinned = true));
      await pumpUntilIo(tester, () => pinned);
    },
  );

  testWidgets(
    'mid-wave interjection lets imminent bubble drain gracefully while canceling remaining speakers',
    (tester) async {
      await _open(tester, chats, _oak);
      api.speakers = (text) => text.startsWith('第一') ? ['lin', 'yun'] : ['yun'];
      await _send(tester, chats, _oak, '第一句');
      await _advance(
        tester,
        () => chats.typingTextFor(_oak) == '${_names['lin']} 正在输入',
      );
      expect(api.committed, isEmpty);

      await _send(tester, chats, _oak, '插一句');
      await _advance(
        tester,
        () => api.gracefulCommits.any((commit) => commit.graceful),
      );
      expect(
        api.gracefulCommits.where((commit) => commit.graceful).toList(),
        hasLength(1),
      );
      expect(api.gracefulCommits.single.card, 'lin');
      expect(api.gracefulCommits.single.index, 0);

      await _advance(tester, () => api.committed.length == 2);
      expect(api.scheduledFlags, hasLength(2));
      expect(api.scheduledFlags.first.interruptedMidWave, isFalse);
      expect(api.scheduledFlags.last.interruptedMidWave, isTrue);
      expect(api.committed.map((c) => c.card).toList(), ['lin', 'yun']);
      await pumpUntilIo(tester, () => api.observations.isNotEmpty);
      await _snapshot(tester, _oak);
    },
  );

  testWidgets(
    'single-step group followup reserves one slot per wave and skips director after quiet pause',
    (tester) async {
      await _open(tester, chats, _oak);
      api.followupCards.addAll(['lin', 'yun']);
      await _send(tester, chats, _oak, '等等发我');
      await _advance(tester, () => api.committed.length == 3);
      expect(api.followupsPrepared, isEmpty);

      await tester.pump(const Duration(seconds: 4));
      expect(api.followupsPrepared, isEmpty);

      await _advance(
        tester,
        () => api.followupsPrepared.length == 1,
        limit: 5000,
      );
      expect(api.scheduled, hasLength(1));

      await _advance(tester, () => api.committed.length == 4);
      expect(api.committed.last.turn, endsWith(':followup'));

      await tester.pump(const Duration(seconds: 9));
      expect(api.followupsPrepared, hasLength(1));
      expect(api.committed, hasLength(4));
      await pumpUntilIo(tester, () => api.observations.isNotEmpty);
      await _snapshot(tester, _oak);
    },
  );

  testWidgets(
    'user message during silent followup countdown cancels pending followup cleanly',
    (tester) async {
      await _open(tester, chats, _oak);
      api.singleBubble = true;
      api.speakers = (_) => ['lin'];
      api.followupCards.add('lin');
      await _send(tester, chats, _oak, '先等会');
      await _advance(tester, () => api.committed.length == 1);

      await tester.pump(const Duration(seconds: 2));
      expect(api.followupsPrepared, isEmpty);

      api.followupCards.clear();
      await _send(tester, chats, _oak, '不用等了');
      await _advance(tester, () => api.committed.length == 2);
      expect(api.scheduledFlags.last.interruptedMidWave, isFalse);

      await tester.pump(const Duration(seconds: 9));
      expect(api.followupsPrepared, isEmpty);
      await pumpUntilIo(tester, () => api.observations.isNotEmpty);
      await _snapshot(tester, _oak);
    },
  );

  testWidgets(
    'group _encodePhotos tags sourceMessageId for current batch, sticker, quoted and recent 2-turn photos',
    (tester) async {
      final pOld = File('${root.path}/old_quoted.png')
        ..writeAsBytesSync(base64Decode(_png));
      final pRecent = File('${root.path}/recent.png')
        ..writeAsBytesSync(base64Decode(_png));
      final pCurrent = File('${root.path}/current.png')
        ..writeAsBytesSync(base64Decode(_png));
      final pSticker = File('${root.path}/sticker.png')
        ..writeAsBytesSync(base64Decode(_png));
      stubMedia(tester, pCurrent);
      final localOld = LunaPickedPhoto(path: pOld.path, name: 'old.png');
      final localRecent = LunaPickedPhoto(
        path: pRecent.path,
        name: 'recent.png',
      );
      await tester.runAsync(() async {
        await LunaChatStorage.persistGroupPhotos(
          _oak,
          [localOld],
          messageId: 'm_old_q',
        );
        await LunaChatStorage.persistGroupPhotos(
          _oak,
          [localRecent],
          messageId: 'm_recent',
        );
      });
      api.history(_oak).addAll([
        _row('m_old_q', 1, '', photos: 1),
        _row('m_a1', 2, '旧回复', card: 'lin'),
        _row('m_u2', 3, '间隔1'),
        _row('m_a2', 4, '间隔回复', card: 'yun'),
        _row('m_recent', 5, '', card: 'lin', photos: 1),
      ]);
      api.singleBubble = true;
      api.speakers = (_) => ['lin'];
      await _open(tester, chats, _oak);

      // Build current batch with one photo (quoting m_old_q) and one unlabeled sticker.
      final turn = chats.messagesFor(_oak);
      expect(turn.map((m) => m.id), containsAll(['m_old_q', 'm_recent']));
      bool? sent;
      unawaited(
        chats
            .send(
              _oak,
              LunaOutgoingMessage(
                text: '看看这几张',
                photos: [LunaPickedPhoto(path: pCurrent.path, name: 'cur.png')],
                replyToMessageId: 'm_old_q',
              ),
            )
            .then((ok) => sent = ok),
      );
      await pumpUntilIo(tester, () => sent != null);
      expect(sent, isTrue);
      bool? stickerSent;
      final sticker = StickerDto(
        stickerId: 'stk_group_1',
        filePath: pSticker.path,
        thumbPath: pSticker.path,
        mimeType: 'image/png',
        isAnimated: false,
        width: 1,
        height: 1,
        sha256: 'group-sticker-hash',
        sortOrder: 0,
        createdAtMs: _int64(_now),
      );
      unawaited(
        chats
            .send(
              _oak,
              const LunaOutgoingMessage(text: ''),
              sticker: sticker,
            )
            .then((ok) => stickerSent = ok),
      );
      await pumpUntilIo(tester, () => stickerSent != null);
      expect(stickerSent, isTrue);
      await _advance(tester, () => api.preparedPhotos.isNotEmpty);
      final currentPhotos = api.preparedPhotos.single;
      final currentId = api
          .history(_oak)
          .firstWhere((r) => r.content == '看看这几张')
          .messageId;
      final stickerId = api
          .history(_oak)
          .firstWhere((r) => r.sticker?.stickerId == 'stk_group_1')
          .messageId;
      expect(
        currentPhotos.map((img) => (img.sourceMessageId, img.isSticker)),
        [
          (currentId, false),
          (stickerId, true),
          ('m_old_q', false),
          ('m_recent', false),
        ],
      );
      await _advance(tester, () => api.committed.length == 1);
      await pumpUntilIo(tester, () => api.observations.isNotEmpty);
      await _snapshot(tester, _oak);
    },
  );
}
