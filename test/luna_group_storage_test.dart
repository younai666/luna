import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_photo_picker.dart';

const _defaultCard = 'luna_default';
const _groupId = 'group_oak';
const _sticker = LunaStickerAttachment(
  filePath: '/files/luna_group_media/group_oak/sticker.gif',
  thumbPath: '/files/luna_group_media/group_oak/sticker.thumb.png',
  isAnimated: true,
  width: 120,
  height: 80,
  stickerId: 'sticker_1',
  description: '猫猫点头',
);
const _groupMessages = [
  LunaChatMessage(
    id: 'msg_80',
    sender: LunaMessageSender.user,
    senderName: '我',
    text: '晚安',
    mentionedCardIds: ['card_lin'],
    isMentionAll: true,
    groupReactions: {'card_xu': '🌙'},
    sentAtMs: 1765000000000,
    localDate: '2025-12-06',
  ),
  LunaChatMessage(
    id: 'msg_81',
    sender: LunaMessageSender.ai,
    senderCardId: 'card_lin',
    senderName: '林晚',
    sticker: _sticker,
    replyToMessageId: 'msg_80',
    sentAtMs: 1765000000200,
    localDate: '2025-12-06',
  ),
];

void main() {
  late Directory root;
  late File privateHistory;

  setUp(() async {
    root = await Directory.systemTemp.createTemp('luna_group_history_');
    LunaChatStorage.storageDirOverride = root.path;
    privateHistory = File('${root.path}/luna_core/chat_history.json');
  });

  tearDown(() async {
    LunaChatStorage.resetForTest();
    await root.delete(recursive: true);
  });

  test(
    'group drafts preserve mention IDs, quotes and staged photos independently',
    () async {
      final file = File('${root.path}/stage.jpg')..writeAsBytesSync([1, 2, 3]);
      final drafts = LunaComposerDrafts();
      await drafts.restore(null);
      final photo = await drafts.stagePhoto(
        LunaPickedPhoto(path: file.path, name: '群草稿.jpg'),
      );
      final scope = LunaComposerDrafts.groupScope(_groupId);
      drafts.update(
        scope,
        text: '@小鱼 ',
        quoteId: 'msg_80',
        photos: [photo],
        mentions: const [(start: 0, end: 4, cardId: 'fish')],
      );
      drafts.update(
        LunaComposerDrafts.roleScope('fish'),
        text: '私聊',
        quoteId: null,
        photos: const [],
      );
      await drafts.flush();
      final restarted = LunaComposerDrafts();
      await restarted.restore(null);
      expect(restarted[scope]?.mentions.single.cardId, 'fish');
      expect(restarted[scope]?.quoteId, 'msg_80');
      expect(restarted[scope]?.photos.single.path, photo.path);
      await restarted.forgetGroup(_groupId);
      expect(restarted[LunaComposerDrafts.roleScope('fish')]?.text, '私聊');
      expect(await File(photo.path).exists(), isFalse);
    },
  );

  test('message-owned photos recover before the feed mirror and list preferences roundtrip', () async {
    final file = File('${root.path}/camera.jpg')..writeAsBytesSync([1, 2, 3]);
    final copied = await LunaChatStorage.persistGroupPhotos(_groupId, [
      LunaPickedPhoto(path: file.path, name: '群照片.jpg'),
    ], messageId: 'gmsg_camera');
    expect(await LunaChatStorage.loadGroupMessages(_groupId), isEmpty);
    final restored = await LunaChatStorage.loadGroupPhotos(
      _groupId,
      'gmsg_camera',
    );
    expect(restored.single.path, copied.single.path);
    expect(restored.single.name, '群照片.jpg');
    expect(await File(restored.single.path).readAsBytes(), [1, 2, 3]);
    const prefs = {_groupId: (pinned: true, readThrough: 'msg_81')};
    await LunaChatStorage.saveGroupListPreferences(prefs);
    expect(await LunaChatStorage.loadGroupListPreferences(), prefs);
    await LunaChatStorage.discardGroupPhotos(_groupId, 'gmsg_camera');
    expect(
      await LunaChatStorage.loadGroupPhotos(_groupId, 'gmsg_camera'),
      isEmpty,
    );
    expect(await file.exists(), isTrue);
  });

  test('private consolidation preserves the group stream and its ID', () async {
    const group = LunaConversationSummary(
      id: 'chat_3',
      groupId: _groupId,
      title: '群名由 SQLite 读取',
      characterCardId: _defaultCard,
    );
    const snapshot = LunaChatHistorySnapshot(
      conversations: [
        LunaConversationSummary(id: 'chat_1', title: '旧私聊'),
        group,
        LunaConversationSummary(
          id: 'chat_2',
          title: '当前私聊',
          characterCardId: _defaultCard,
        ),
      ],
      messagesByConversation: {
        'chat_1': [
          LunaChatMessage(
            id: 'msg_1',
            sender: LunaMessageSender.user,
            text: '私聊一',
          ),
        ],
        'chat_2': [
          LunaChatMessage(
            id: 'msg_2',
            sender: LunaMessageSender.user,
            text: '私聊二',
          ),
        ],
        'chat_3': _groupMessages,
      },
      activeConversationId: 'chat_3',
      conversationSeq: 2,
      messageSeq: 2,
    );
    final merged = LunaChatStorage.consolidateByCharacterCard(
      snapshot,
      defaultCardId: _defaultCard,
    );

    expect(merged.changed, isTrue);
    expect(merged.mergedSourceIdsByTarget, {
      'chat_4': ['chat_1', 'chat_2'],
    });
    expect(merged.snapshot.conversations, hasLength(2));
    expect(merged.snapshot.conversations.last, same(group));
    expect(merged.snapshot.activeConversationId, 'chat_3');
    expect(merged.snapshot.messageSeq, 2);
    expect(
      merged.snapshot.messagesByConversation['chat_3'],
      same(_groupMessages),
    );
    expect(await LunaChatStorage.save(merged.snapshot), isTrue);

    final manifest = jsonDecode(await privateHistory.readAsString()) as Map;
    final groupRow = (manifest['conversations'] as List).last as Map;
    expect(groupRow['groupId'], _groupId);
    expect(groupRow.containsKey('title'), isFalse);
    expect(groupRow.containsKey('characterCardId'), isFalse);
    LunaChatStorage.resetForTest();
    LunaChatStorage.storageDirOverride = root.path;
    final restored = (await LunaChatStorage.load())!;
    expect(restored.conversations.last.isGroup, isTrue);
    expect(restored.conversations.last.characterCardId, isNull);
    expect(restored.messageSeq, 2);
    expect(restored.messagesByConversation['chat_3']!.last.id, 'msg_81');
    expect(
      restored.messagesByConversation['chat_3']!.last.replyGroupId,
      isNull,
    );
    expect(
      LunaChatStorage.consolidateByCharacterCard(
        restored,
        defaultCardId: _defaultCard,
      ).changed,
      isFalse,
    );
  });

  test('group snapshot round-trips mentions, reactions and stickers', () async {
    expect(await LunaChatStorage.loadGroupMessages(_groupId), isEmpty);
    await LunaChatStorage.saveGroupMessages(_groupId, _groupMessages);
    expect(await privateHistory.exists(), isFalse);

    LunaChatStorage.resetForTest();
    LunaChatStorage.storageDirOverride = root.path;
    final restored = await LunaChatStorage.loadGroupMessages(_groupId);
    expect(restored.map((message) => message.id), ['msg_80', 'msg_81']);
    expect(restored.first.senderCardId, isNull);
    expect(restored.first.senderName, '我');
    expect(restored.first.mentionedCardIds, ['card_lin']);
    expect(restored.first.isMentionAll, isTrue);
    expect(restored.first.groupReactions, {'card_xu': '🌙'});
    final reply = restored.last.copyWith(groupReactions: {'card_xu': '❤️'});
    expect(reply.senderCardId, 'card_lin');
    expect(reply.senderName, '林晚');
    expect(reply.replyToMessageId, 'msg_80');
    expect(reply.replyGroupId, isNull);
    expect(reply.sentAtMs, _groupMessages.last.sentAtMs);
    expect(reply.localDate, _groupMessages.last.localDate);
    expect(reply.groupReactions, {'card_xu': '❤️'});
    expect(reply.sticker!.stickerId, _sticker.stickerId);
    expect(reply.sticker!.description, _sticker.description);
    expect(reply.sticker!.isAnimated, isTrue);
    expect(reply.sticker!.filePath, _sticker.filePath);
    expect(reply.sticker!.thumbPath, _sticker.thumbPath);
  });

  test(
    'clear serializes with saves and leaves v1 private history intact',
    () async {
      await privateHistory.parent.create(recursive: true);
      const legacyPrivate = {
        'version': 1,
        'conversations': [
          {'id': 'chat_1', 'title': '旧私聊'},
        ],
        'messagesByConversation': {
          'chat_1': [
            {'id': 'msg_1', 'sender': 'user', 'text': '你好'},
          ],
        },
      };
      await privateHistory.writeAsString(jsonEncode(legacyPrivate));
      final librarySticker = File('${root.path}/luna_stickers/global.gif');
      await librarySticker.parent.create();
      await librarySticker.writeAsBytes([1]);
      final privateSticker = File(
        '${root.path}/luna_chat_media/chat_1/private.gif',
      );
      await privateSticker.parent.create(recursive: true);
      await privateSticker.writeAsBytes([2]);

      final save = LunaChatStorage.saveGroupMessages(_groupId, _groupMessages);
      final otherGroup = LunaChatStorage.saveGroupMessages(
        'group_pine',
        _groupMessages,
      );
      final active = LunaChatStorage.loadGroupMessages(_groupId);
      final clear = LunaChatStorage.clearGroupMessages(_groupId);
      await Future.wait([save, otherGroup, clear]);
      expect(await active, hasLength(2));
      expect(await LunaChatStorage.loadGroupMessages(_groupId), isEmpty);
      expect(
        await LunaChatStorage.loadGroupMessages('group_pine'),
        hasLength(2),
      );
      await LunaChatStorage.clearGroupMessages(_groupId);
      expect(await librarySticker.readAsBytes(), [1]);
      expect(await privateSticker.readAsBytes(), [2]);
      expect(jsonDecode(await privateHistory.readAsString()), legacyPrivate);
      final private = (await LunaChatStorage.load())!
          .messagesByConversation['chat_1']!
          .single;
      expect(private.text, '你好');
      expect(private.senderCardId, isNull);
      expect(private.groupReactions, isEmpty);
    },
  );

  test('a failed group write preserves its previous snapshot', () async {
    await LunaChatStorage.saveGroupMessages(_groupId, _groupMessages);
    final stage = Directory(
      '${root.path}/luna_core/group_history/group_$_groupId.json.tmp',
    );
    await stage.create();
    await expectLater(
      LunaChatStorage.saveGroupMessages(_groupId, [_groupMessages.first]),
      throwsA(isA<FileSystemException>()),
    );
    expect(await LunaChatStorage.loadGroupMessages(_groupId), hasLength(2));
    await stage.delete();
    await LunaChatStorage.saveGroupMessages(_groupId, [_groupMessages.first]);
    expect(await LunaChatStorage.loadGroupMessages(_groupId), hasLength(1));
    await expectLater(
      LunaChatStorage.clearGroupMessages('../../chat_history.json'),
      throwsArgumentError,
    );
  });
}
