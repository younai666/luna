import 'dart:async';
import 'dart:io';

import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show PlatformInt64, PlatformInt64Util;
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/src/rust/api/chat_completion.dart' show ChatImageInput;
import 'package:luna/src/rust/api/stickers.dart' show StickerMediaDto;
import 'package:luna/src/rust/frb_generated.dart';

const _group = 'group_oak';
const _frame = StickerMediaDto(
  stickerId: 'sticker_oak',
  filePath: '/files/luna_group_media/group_oak/oak.webp',
  thumbPath: '/files/luna_group_media/group_oak/oak.thumb.png',
  mimeType: 'image/webp',
  isAnimated: true,
  width: 64,
  height: 64,
  sha256: 'fixture',
  description: '橡树在点头',
);

GroupMessageDto _message(
  int position, {
  String? card,
  bool recalled = false,
  bool system = false,
  bool mentionsUser = false,
  int photoCount = 0,
  StickerMediaDto? sticker,
}) => GroupMessageDto(
  position: PlatformInt64Util.from(position),
  messageId: 'group_msg_$position',
  senderCardId: card,
  senderName: card == null ? '我' : '林晚',
  content: mentionsUser ? '😀@秋禾 好' : '消息 $position',
  mentionedCardIds: const ['card_lin'],
  isMentionAll: position == 1,
  isSystemEvent: system,
  mentionsUser: mentionsUser,
  reactions: const [GroupReactionDto(cardId: 'card_lin', emoji: '👍')],
  stickerId: sticker?.stickerId,
  stickerDesc: sticker?.description,
  sticker: sticker,
  photoCount: photoCount,
  replyToMessageId: position > 1 ? 'group_msg_${position - 1}' : null,
  sentAtMs: PlatformInt64Util.from(1_765_000_000_000 + position),
  localDate: '2025-12-06',
  localOffsetMinutes: 540,
  recalled: recalled,
);

class _Api extends RustLibApi {
  final messages = <GroupMessageDto>[];
  final cursors = <int?>[];
  final snapshotReadStarted = Completer<void>();
  final replyStarted = Completer<void>();
  final pendingReply = Completer<GroupReplyResultDto>();
  Completer<void>? blockSnapshotRead;
  int cleared = 0;
  int deleted = 0;

  @override
  Future<List<GroupMessageDto>> crateApiGroupChatListGroupMessages({
    required String groupId,
    PlatformInt64? beforePosition,
    required int limit,
  }) async {
    final cursor = beforePosition?.toInt();
    cursors.add(cursor);
    if (blockSnapshotRead case final wait?) {
      snapshotReadStarted.complete();
      await wait.future;
    }
    return messages.reversed
        .where((row) => cursor == null || row.position.toInt() < cursor)
        .take(limit)
        .toList()
        .reversed
        .toList();
  }

  @override
  Future<void> crateApiGroupChatClearChatGroupHistory({
    required String groupId,
  }) async {
    cleared++;
    messages.clear();
  }

  @override
  Future<void> crateApiGroupChatDeleteChatGroup({
    required String groupId,
  }) async {
    deleted++;
    messages.clear();
  }

  @override
  Future<GroupReplyResultDto> crateApiGroupChatGenerateGroupReply({
    required String groupId,
    required String turnId,
    required String cardId,
    required List<ChatImageInput> currentPhotos,
  }) {
    replyStarted.complete();
    return pendingReply.future;
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  late Directory root;
  late _Api api;

  setUp(() async {
    root = await Directory.systemTemp.createTemp('luna_group_bridge_');
    LunaChatStorage.storageDirOverride = root.path;
    api = _Api();
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
  });

  tearDown(() async {
    LunaChatStorage.resetForTest();
    await root.delete(recursive: true);
  });

  test('maps SQLite ownership, sender details and recalled media', () {
    final summary = LunaGroupBridge.toConversationSummary(
      GroupSummaryDto(
        groupId: _group,
        name: '群聊',
        announcement: '公告',
        userGroupNickname: '',
        createdAtMs: PlatformInt64Util.from(1),
        updatedAtMs: PlatformInt64Util.from(1),
        memberCount: 2,
      ),
    );
    expect(summary.isGroup, isTrue);
    expect(summary.characterCardId, isNull);
    expect(summary.title, '群聊');

    final sent = LunaGroupBridge.toChatMessage(
      _message(2, card: 'card_lin', sticker: _frame),
    );
    expect(sent.sender, LunaMessageSender.ai);
    expect(sent.senderName, '林晚');
    expect(sent.senderCardId, 'card_lin');
    expect(sent.mentionedCardIds, ['card_lin']);
    expect(sent.groupReactions, {'card_lin': '👍'});
    expect(sent.replyToMessageId, 'group_msg_1');
    expect(sent.sentAtOffsetMinutes, 540);
    expect(sent.sticker!.description, _frame.description);
    expect(sent.sticker!.isAnimated, isTrue);

    final recalled = LunaGroupBridge.toChatMessage(
      _message(2, card: 'card_lin', recalled: true, sticker: _frame),
    );
    expect(recalled.isRecalled, isTrue);
    expect(recalled.text, isEmpty);
    expect(recalled.sticker, isNull);
    expect(recalled.recall, isNull);
  });

  test('system events and user mentions survive a group snapshot', () async {
    api.messages.addAll([
      _message(1, system: true),
      _message(2, card: 'card_lin', mentionsUser: true),
    ]);
    await LunaGroupBridge.syncMessages(_group);
    final saved = await LunaGroupBridge.loadCachedMessages(_group);
    expect(saved.first.isSystemEvent, isTrue);
    expect(saved.first.isUser, isFalse);
    expect(saved.last.mentionsUser, isTrue);
    expect(saved.last.groupPosition, 2);
  });

  test('syncs all pages and keeps photos across a later refresh', () async {
    api.messages.addAll([
      _message(1, photoCount: 1),
      _message(2, recalled: true, card: 'card_lin', sticker: _frame),
      for (var i = 3; i <= 201; i++) _message(i),
    ]);
    final picked = await File('${root.path}/picked.png')
        .writeAsBytes([1, 2, 3]);
    final photos = {
      'group_msg_1': [LunaPickedPhoto(path: picked.path, name: 'picked.png')],
    };
    final synced = await LunaGroupBridge.syncMessages(
      _group,
      newPhotos: photos,
    );
    expect(api.cursors, [null, 2]);
    expect(synced, hasLength(201));
    expect(synced.first.id, 'group_msg_1');
    expect(synced.first.isMentionAll, isTrue);
    expect(synced.last.id, 'group_msg_201');
    final archived = File(synced.first.photos.single.path);
    expect(
      await archived.parent.resolveSymbolicLinks(),
      await Directory('${root.path}/luna_group_media/$_group')
          .resolveSymbolicLinks(),
    );
    await picked.delete();

    final refreshed = await LunaGroupBridge.syncMessages(
      _group,
      newPhotos: photos,
    );
    expect(refreshed.first.photos.single.path, archived.path);
    expect(await archived.readAsBytes(), [1, 2, 3]);
    final cached = await LunaGroupBridge.loadCachedMessages(_group);
    expect(cached[1].isRecalled, isTrue);
    expect(cached[1].text, isEmpty);
    expect(cached[1].sticker, isNull);
  });

  test(
    'clear waits for a mirror write and bypasses in-flight replies',
    () async {
      api.messages.add(_message(1));
      final reply = LunaGroupBridge.generateReply(
        groupId: _group,
        turnId: 'turn_1',
        cardId: 'card_lin',
      );
      await api.replyStarted.future;

      final block = api.blockSnapshotRead = Completer<void>();
      final mirror = LunaGroupBridge.syncMessages(_group);
      await api.snapshotReadStarted.future;
      final clear = LunaGroupBridge.clearHistory(_group);
      block.complete();
      expect(await mirror, hasLength(1));
      await clear;
      expect(api.cleared, 1);
      expect(await LunaGroupBridge.loadCachedMessages(_group), isEmpty);
      expect(api.pendingReply.isCompleted, isFalse);
      api.pendingReply.complete(
        const GroupReplyResultDto(
          status: GroupReplyStatus.superseded,
          messages: [],
          observerReactions: [],
        ),
      );
      expect((await reply).status, GroupReplyStatus.superseded);

      api.blockSnapshotRead = null;
      api.messages.add(_message(1));
      await LunaGroupBridge.syncMessages(_group);
      await LunaGroupBridge.delete(_group);
      expect(api.deleted, 1);
      expect(await LunaGroupBridge.loadCachedMessages(_group), isEmpty);
    },
  );
}
