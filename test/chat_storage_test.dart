import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:luna/luna_chat_engine.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/src/rust/api/private_chat.dart';

import 'support/private_chat_fixture.dart';

void main() {
  late Directory storage;

  setUp(() async {
    storage = await Directory.systemTemp.createTemp('luna_history_');
    LunaChatStorage.storageDirOverride = storage.path;
  });

  tearDown(() async {
    LunaChatStorage.resetForTest();
    await storage.delete(recursive: true);
  });

  test('reports an avatar copy failure before recording a new path', () async {
    final source = await File('${storage.path}/picked.png')
        .writeAsBytes([1, 2, 3]);
    final blockedDirectory = await File('${storage.path}/luna_avatars')
        .writeAsString('fixture blocking directory creation');

    await expectLater(
      LunaChatStorage.persistCharacterAvatar(
        cardId: 'luna_default',
        sourcePath: source.path,
      ),
      throwsA(isA<FileSystemException>()),
    );

    await blockedDirectory.delete();
    final saved = await LunaChatStorage.persistCharacterAvatar(
      cardId: 'luna_default',
      sourcePath: source.path,
    );
    expect(
      await File(saved).parent.resolveSymbolicLinks(),
      await Directory('${storage.path}/luna_avatars').resolveSymbolicLinks(),
    );
    expect(await File(saved).readAsBytes(), [1, 2, 3]);
  });

  test('a failed photo promotion removes the copies from that batch', () async {
    final source = await File('${storage.path}/picked.png').writeAsBytes([1]);
    final photo = LunaPickedPhoto(path: source.path, name: 'picked.png');
    final existing = await LunaChatStorage.persistConversationPhotos(
      conversationId: 'chat_1',
      photos: [photo],
    );

    await expectLater(
      LunaChatStorage.persistConversationPhotos(
        conversationId: 'chat_1',
        photos: [
          photo,
          LunaPickedPhoto(
            path: '${storage.path}/missing.png',
            name: 'missing.png',
          ),
        ],
      ),
      throwsA(isA<FileSystemException>()),
    );

    final original = File(existing.single.path);
    final remaining = await original.parent
        .list()
        .map((file) => file.path)
        .toList();
    expect(remaining, [original.path]);
  });

  test('media paths sanitize both directory ids and photo basenames', () async {
    final source = await File('${storage.path}/猫 photo.1.png')
        .writeAsBytes([1, 2]);
    final mediaRoot = '${storage.path}${Platform.pathSeparator}luna_chat_media';
    for (final (id, folder) in [(r'chat/春\夜', 'chat____'), ('..', 'conv')]) {
      final saved = (await LunaChatStorage.persistConversationPhotos(
        conversationId: id,
        photos: [LunaPickedPhoto(path: source.path, name: '猫 photo.1.png')],
      )).single;
      expect(
        File(saved.path).parent.path,
        '$mediaRoot${Platform.pathSeparator}$folder',
      );
      expect(saved.path, endsWith('__photo.1.png'));
      expect(await File(saved.path).readAsBytes(), [1, 2]);
      expect(saved.name, '猫 photo.1.png');
    }
  });

  test(
    'a failed promotion still lets queued media operations run in order',
    () async {
      final source = await File('${storage.path}/picked.png')
          .writeAsBytes([1, 2]);
      final failed = expectLater(
        LunaChatStorage.persistConversationPhotos(
          conversationId: 'chat_1',
          photos: <Object>[1].cast<LunaPickedPhoto>(),
        ),
        throwsA(isA<TypeError>()),
      );
      final promotion = LunaChatStorage.persistConversationPhotos(
        conversationId: 'chat_1',
        photos: [LunaPickedPhoto(path: source.path, name: 'picked.png')],
      );
      final deletion = LunaChatStorage.deleteConversationMedia('chat_1');

      await failed;
      final promoted = (await promotion).single;
      await deletion;
      expect(promoted.path, isNot(source.path));
      expect(await File(promoted.path).exists(), isFalse);
      expect(await source.exists(), isTrue);
    },
  );

  test('commits only inserted, removed, and changed message rows', () {
    final before = [
      for (var i = 0; i < 1024; i++)
        LunaChatMessage(
          id: 'msg_$i',
          sender: LunaMessageSender.user,
          text: '旧消息',
        ),
    ];
    const staged = LunaChatMessage(
      id: 'new',
      sender: LunaMessageSender.ai,
      text: '新回复',
      replyDeferred: true,
      replyTurnId: 'msg_1022',
    );
    final after = [
      ...before.take(1022),
      before[1022].copyWith(reactionEmoji: '❤️'),
      staged,
    ];
    final edit = LunaPrivateChatStorage.messageEdit('chat_1', before, after)!;
    expect(edit.removedIds, ['msg_1023']);
    expect(edit.updates.single.id, 'msg_1022');
    expect(edit.updates.single.reactionEmoji, '❤️');
    expect(edit.insertions.single.afterId, 'msg_1022');
    expect(edit.insertions.single.messages.single.text, '新回复');
    expect(
      LunaPrivateChatStorage.messageEdit('chat_1', after, [...after]),
      isNull,
    );
  });

  test(
    'a failed migration stops chat edits and reports the storage error',
    () async {
      final db = privateChatFixture(storage.path);
      final errors = <String>[];
      db.readError = '旧版聊天记录格式无效';
      final chat = LunaChatEngine(
        onToast: (message, {bool isError = false}) {
          if (isError) errors.add(message);
        },
      );
      addTearDown(chat.dispose);
      await chat.waitForHistoryReady();
      expect(chat.historyLoadFailed, isTrue);
      await chat.togglePinRole('luna_default');
      expect(errors, ['旧版聊天记录格式无效']);
      expect(db.commits, isEmpty);
    },
  );

  test(
    'failed SQLite writes remain queued in order until successfully committed',
    () async {
      final db = privateChatFixture(storage.path);
      final before = const LunaChatHistorySnapshot(
        conversations: [LunaConversationSummary(id: 'chat_1', title: '聊天')],
        messagesByConversation: {},
        activeConversationId: 'chat_1',
        conversationSeq: 1,
        messageSeq: 0,
      );
      expect(await seedPrivateHistory(before), isTrue);
      const user = LunaChatMessage(
        id: 'msg_1',
        sender: LunaMessageSender.user,
        text: '你好 🌙',
      );
      final insert = LunaPrivateChatStorage.messageEdit('chat_1', [], [user])!;
      final update = LunaPrivateChatStorage.messageEdit(
        'chat_1',
        [user],
        [user.copyWith(reactionEmoji: '🥰')],
      )!;
      Future<bool> commit(PrivateChatEditDto edit) =>
          LunaPrivateChatStorage.commit(
            PrivateChatBatchDto(
              conversations: [],
              deletedIds: [],
              edits: [edit],
              drafts: [],
            ),
          );
      db.beforeCommit = (_) async => throw '单聊磁盘暂时不可写';
      expect(await commit(insert), isFalse);
      expect(db.messages['chat_1'], isNull);
      db.beforeCommit = null;
      expect(await commit(update), isTrue);
      expect(db.commits.skip(1).map((batch) => batch.edits.single), [
        insert,
        update,
      ]);
      final restored = (await readPrivateHistory())!
          .messagesByConversation['chat_1']!
          .single;
      expect(restored.text, '你好 🌙');
      expect(restored.reactionEmoji, '🥰');
    },
  );

  test(
    'deferred startup recovery stays bounded to the tail page and caps backward scans',
    () async {
      final db = privateChatFixture(storage.path);
      final oldMessages = List<LunaChatMessage>.generate(
        500,
        (i) => LunaChatMessage(
          id: 'm_$i',
          sender: i.isEven ? LunaMessageSender.user : LunaMessageSender.ai,
          text: '历史消息 $i',
          sentAtMs: 1000 + i * 100,
        ),
      );
      oldMessages.add(
        const LunaChatMessage(
          id: 'ai_orphan',
          sender: LunaMessageSender.ai,
          text: '尾窗孤儿回复',
          sentAtMs: 999999,
          replyTurnId: 'turn_orphan',
          replyDeferred: false,
        ),
      );
      final snapshot = LunaChatHistorySnapshot(
        conversations: const [
          LunaConversationSummary(
            id: 'chat_big',
            title: '大历史',
            characterCardId: 'luna_default',
          ),
        ],
        messagesByConversation: {'chat_big': oldMessages},
        activeConversationId: 'chat_big',
        conversationSeq: 1,
        messageSeq: 501,
      );
      expect(await seedPrivateHistory(snapshot), isTrue);
      db.pageReads.clear();

      final chat = LunaChatEngine();
      addTearDown(chat.dispose);
      await chat.waitForHistoryReady();

      // Startup recovery must read only a single 192-row tail page (not full history).
      expect(db.pageReads.length, 1);
      final loaded = chat.visibleMessagesForCard('luna_default');
      expect(loaded.length, LunaPrivateChatStorage.pageSize);
      expect(loaded.last.id, 'ai_orphan');
      expect(loaded.last.replyTurnId, isNull);
    },
  );

  test(
    'loadPage caps extreme call-transcript runs and batches failed reply groups',
    () async {
      final db = privateChatFixture(storage.path);
      // 2000 call-transcript rows with no regular bubbles would otherwise loop 11+ pages.
      final transcriptRun = List<LunaChatMessage>.generate(
        2000,
        (i) => LunaChatMessage(
          id: 'call_u_$i',
          sender: LunaMessageSender.user,
          text: '通话语音 $i',
          callId: 'call_1',
          sentAtMs: 1000 + i,
        ),
      );
      expect(
        await seedPrivateHistory(
          LunaChatHistorySnapshot(
            conversations: const [
              LunaConversationSummary(id: 'chat_call', title: '长通话'),
            ],
            messagesByConversation: {'chat_call': transcriptRun},
            activeConversationId: 'chat_call',
            conversationSeq: 1,
            messageSeq: 2000,
          ),
        ),
        isTrue,
      );
      db.pageReads.clear();
      final feedPage = await LunaPrivateChatStorage.loadPage(
        'chat_call',
        forFeed: true,
      );
      expect(db.pageReads.length, 8);
      expect(feedPage.prefix, isNotNull);

      // Extreme failed send run across page boundary is hard-capped at 32 backward steps.
      final failedSplit = List<LunaChatMessage>.generate(
        250,
        (i) => LunaChatMessage(
          id: 'f_$i',
          sender: LunaMessageSender.user,
          text: '失败消息 $i',
          sentAtMs: 1000 + i,
          replyGroupId: i >= 10 && i < 65 ? 'grp_split' : null,
          replyState: i >= 10 && i < 65 ? LunaReplyState.failed : null,
        ),
      );
      expect(
        await seedPrivateHistory(
          LunaChatHistorySnapshot(
            conversations: const [
              LunaConversationSummary(id: 'chat_fail', title: '合发失败'),
            ],
            messagesByConversation: {'chat_fail': failedSplit},
            activeConversationId: 'chat_fail',
            conversationSeq: 1,
            messageSeq: 250,
          ),
        ),
        isTrue,
      );
      db.pageReads.clear();
      final failPage = await LunaPrivateChatStorage.loadPage('chat_fail');
      // 1 tail page (192 rows) + capped 32 steps = 33 total reads (not 49).
      expect(db.pageReads.length, 33);
      expect(failPage.messages.length, 192 + 32);
    },
  );
}
