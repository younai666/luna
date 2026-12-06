import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_directive_sanitizer.dart';
import 'package:luna/services/luna_photo_picker.dart';

const _empty = LunaChatHistorySnapshot(
  conversations: [],
  messagesByConversation: {},
  activeConversationId: null,
  conversationSeq: 1,
  messageSeq: 1,
);

LunaChatHistorySnapshot _snapshot(
  String text, {
  String? characterCardId,
  List<LunaChatMessage>? messages,
}) => LunaChatHistorySnapshot(
  conversations: [
    LunaConversationSummary(
      id: 'chat_1',
      title: 'Chat',
      characterCardId: characterCardId,
    ),
  ],
  messagesByConversation: {
    'chat_1':
        messages ??
        [
          LunaChatMessage(
            id: 'msg_1',
            sender: LunaMessageSender.user,
            text: text,
          ),
        ],
  },
  activeConversationId: 'chat_1',
  conversationSeq: 1,
  messageSeq: 1,
);

File _firstBlock(File manifest) {
  final catalog = jsonDecode(manifest.readAsStringSync()) as Map;
  final blocks = (catalog['blocks'] as Map).values.first as List;
  final name = (blocks.first as List).first;
  return File.fromUri(manifest.uri.resolve('chat_history_parts/$name'));
}

void main() {
  late Directory storage;
  late File history;
  late File backup;

  setUp(() async {
    storage = await Directory.systemTemp.createTemp('luna_history_');
    LunaChatStorage.storageDirOverride = storage.path;
    history = File('${storage.path}/luna_core/chat_history.json');
    backup = File('${history.path}.bak');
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

  test('history writes the same JSON UTF-8 bytes', () async {
    const text = '草稿🌙\n\u0000"\\\ud800';
    expect(await LunaChatStorage.save(_snapshot(text)), isTrue);
    final bytes = await history.readAsBytes();
    final decoded = jsonDecode(utf8.decode(bytes));
    expect(bytes, utf8.encode(jsonEncode(decoded)));
    final restored = (await LunaChatStorage.load())!;
    expect(restored.messagesByConversation['chat_1']!.single.text, text);
  });

  test(
    'keeps only a same-chat quote ID alongside the original message text',
    () async {
      const messages = [
        LunaChatMessage(id: 'msg_1', sender: LunaMessageSender.ai, text: '去海边'),
        LunaChatMessage(
          id: 'msg_2',
          sender: LunaMessageSender.user,
          text: '周六？',
          replyToMessageId: 'msg_1',
        ),
        LunaChatMessage(
          id: 'msg_3',
          sender: LunaMessageSender.ai,
          text: '我下午有空。',
          replyToMessageId: 'msg_2',
        ),
      ];
      expect(
        await LunaChatStorage.save(_snapshot('', messages: messages)),
        isTrue,
      );
      final raw = await _firstBlock(history).readAsString();
      expect(raw, contains('"replyToMessageId":"msg_1"'));
      expect(raw, isNot(contains('REPLY_QUOTE')));
      expect(raw, isNot(contains('LOCAL_TIME')));
      expect(raw, isNot(contains('QREF')));
      expect(raw, isNot(contains('[[U:')));
      final restored =
          (await LunaChatStorage.load())!.messagesByConversation['chat_1']!;
      expect(restored.first.replyToMessageId, isNull);
      expect(restored[1].replyToMessageId, 'msg_1');
      expect(restored.last.replyToMessageId, 'msg_2');
      expect(
        restored.last.copyWith(reactionEmoji: '🌙').replyToMessageId,
        'msg_2',
      );
      expect(restored.last.text, '我下午有空。');
    },
  );

  test(
    'restores an older reply group when message IDs identify its user turn',
    () async {
      const messages = [
        LunaChatMessage(
          id: 'msg_1',
          sender: LunaMessageSender.user,
          text: 'User',
        ),
        LunaChatMessage(
          id: 'msg_2',
          sender: LunaMessageSender.ai,
          text: 'First',
          sentAtMs: 1000,
        ),
        LunaChatMessage(
          id: 'msg_3',
          sender: LunaMessageSender.ai,
          text: 'Resumed',
          sentAtMs: 91000,
          sentAtOffsetMinutes: -210,
        ),
        LunaChatMessage(
          id: 'msg_8',
          sender: LunaMessageSender.ai,
          text: 'Unrelated',
          sentAtMs: 182000,
        ),
        LunaChatMessage(
          id: 'msg_9',
          sender: LunaMessageSender.user,
          text: 'Again',
          replyTurnId: 'msg_9',
          replyState: LunaReplyState.failed,
        ),
        LunaChatMessage(
          id: 'msg_11',
          sender: LunaMessageSender.ai,
          text: 'Staged',
          replyTurnId: 'msg_9',
          replyDeferred: true,
        ),
      ];
      expect(
        await LunaChatStorage.save(_snapshot('', messages: messages)),
        isTrue,
      );
      final restored =
          (await LunaChatStorage.load())!.messagesByConversation['chat_1']!;
      expect(restored.map((m) => m.replyGroupId), [
        null,
        'msg_1',
        'msg_1',
        null,
        'msg_9',
        'msg_9',
      ]);
      expect(restored[1].sentAtOffsetMinutes, isNull);
      expect(restored[2].sentAtMs, 91000);
      expect(restored[2].sentAtOffsetMinutes, -210);
      expect(restored[2].replyTurnId, isNull);
      expect(restored[4].replyTurnId, isNull);
      expect(restored[4].failedReplyGroupId, 'msg_9');
      expect(restored.last.replyDeferred, isTrue);
    },
  );

  test(
    'repairs duplicate IDs in one v2 conversation above its largest ID',
    () async {
      final snapshot = _snapshot(
        '',
        characterCardId: 'card',
        messages: const [
          LunaChatMessage(
            id: 'msg_900',
            sender: LunaMessageSender.user,
            text: 'earlier',
          ),
          LunaChatMessage(
            id: 'msg_900',
            sender: LunaMessageSender.user,
            text: 'later',
          ),
          LunaChatMessage(
            id: 'msg_901',
            sender: LunaMessageSender.ai,
            text: 'quoted',
            replyToMessageId: 'msg_900',
          ),
        ],
      );
      expect(await LunaChatStorage.save(snapshot), isTrue);
      LunaChatStorage.resetForTest();
      LunaChatStorage.storageDirOverride = storage.path;
      final loaded = (await LunaChatStorage.load())!;
      expect(loaded.messageSeq, 901);
      final repaired = LunaChatStorage.consolidateByCharacterCard(
        loaded,
        defaultCardId: 'card',
      );
      final messages = repaired.snapshot.messagesByConversation['chat_1']!;
      expect(repaired.changed, isTrue);
      expect(messages.map((message) => message.id), [
        'msg_900',
        'msg_902',
        'msg_901',
      ]);
      expect(messages.last.replyToMessageId, 'msg_902');
      expect(repaired.snapshot.messageSeq, 902);
    },
  );

  test('invalid saved timestamps do not remove the message', () async {
    const message = LunaChatMessage(
      id: 'msg_1',
      sender: LunaMessageSender.user,
      text: 'kept',
      sentAtMs: 8_640_000_000_000_001,
    );
    expect(
      await LunaChatStorage.save(_snapshot('', messages: [message])),
      isTrue,
    );
    final restored = (await LunaChatStorage.load())!
        .messagesByConversation['chat_1']!
        .single;
    expect(restored.text, message.text);
    expect(restored.sentAtMs, isNull);
  });

  test('recall and correction survive a reload with the original line only in context', () async {
    const original = LunaChatMessage(
      id: 'msg_2',
      sender: LunaMessageSender.ai,
      text: '差点说漏嘴',
      sentAtMs: 1000,
    );
    final recalled = original.copyWith(
      text: '',
      recall: (text: original.text, atMs: 2200),
    );
    const correction = LunaChatMessage(
      id: 'msg_3',
      sender: LunaMessageSender.ai,
      text: '我是说，路上小心',
      sentAtMs: 2500,
    );
    const user = LunaChatMessage(
      id: 'msg_1',
      sender: LunaMessageSender.user,
      text: '[[RECALL:shy]]',
      localDate: '2026-11-30',
    );
    expect(
      await LunaChatStorage.save(
        _snapshot('', messages: [user, recalled, correction]),
      ),
      isTrue,
    );
    final restored =
        (await LunaChatStorage.load())!.messagesByConversation['chat_1']!;
    expect(restored.map((message) => message.id), ['msg_1', 'msg_2', 'msg_3']);
    expect(restored.first.sentAtMs, isNull);
    expect(restored.first.text, user.text);
    expect(restored.first.localDate, '2026-11-30');
    expect(restored[1].localDate, isNull);
    expect(restored[1].isRecalled, isTrue);
    expect(restored[1].text, isEmpty);
    expect(restored[1].recall, recalled.recall);
    expect(restored[1].sentAtMs, 1000);
    expect(restored.last.sentAtMs, 2500);
    expect(restored.last.text, correction.text);
    final context = LunaDirectiveSanitizer.assistantContextText(
      restored[1].text,
      recalledText: restored[1].recall?.text,
    );
    expect(context, '【角色已撤回｜仅供续聊】差点说漏嘴');
    expect(
      LunaDirectiveSanitizer.sanitizeAssistantVisibleText(context),
      isEmpty,
    );
  });

  test(
    'assistant recall syntax and echoed context stay out of visible text',
    () {
      final raw = [
        '前一句［［RECALL：shy］］',
        '`RECALL:typo`RECALL:slip',
        '【角色已撤回｜仅供续聊】草稿',
        '[[RECA',
        '[[R',
        '[[RECALL:unknown]',
        '后一句',
      ].join('\n');
      expect(
        LunaDirectiveSanitizer.sanitizeAssistantVisibleText(raw),
        '前一句\n后一句',
      );
    },
  );

  test(
    'queued writes persist the most recent snapshot and recover from backup',
    () async {
      expect(await LunaChatStorage.save(_snapshot('previous')), isTrue);
      final writes = [
        LunaChatStorage.save(_snapshot('intermediate')),
        LunaChatStorage.save(_snapshot('most recent')),
      ];
      expect(await LunaChatStorage.flushPending(), isTrue);
      expect(await Future.wait(writes), everyElement(isTrue));
      expect(
        await _firstBlock(history).readAsString(),
        contains('most recent'),
      );
      expect(
        await _firstBlock(history).readAsString(),
        isNot(contains('intermediate')),
      );
      await history.writeAsString('incomplete');
      final restored = await LunaChatStorage.load();
      expect(
        restored?.messagesByConversation['chat_1']?.single.text,
        'previous',
      );
      expect(await _firstBlock(history).readAsString(), contains('previous'));
      final files = await history.parent.list().toList();
      final quarantined = files.whereType<File>().singleWhere(
        (file) =>
            file.uri.pathSegments.last.startsWith('chat_history.json.corrupt-'),
      );
      expect(await quarantined.readAsString(), 'incomplete');
      expect(await LunaChatStorage.save(_snapshot('after recovery')), isTrue);
      expect(await _firstBlock(backup).readAsString(), contains('previous'));
    },
  );

  test(
    'a damaged message block restores the immediately preceding manifest',
    () async {
      expect(await LunaChatStorage.save(_snapshot('before')), isTrue);
      expect(await LunaChatStorage.save(_snapshot('after')), isTrue);
      await _firstBlock(history).writeAsString('[]');
      final restored = await LunaChatStorage.load();
      expect(restored!.messagesByConversation['chat_1']!.single.text, 'before');
      expect(backup.existsSync(), isFalse);
    },
  );

  test(
    'upgrades v1 history and only replaces blocks changed by an append',
    () async {
      await history.parent.create(recursive: true);
      await history.writeAsString(
        jsonEncode({
          'version': 1,
          'activeConversationId': 'chat_1',
          'conversationSeq': 2,
          'messageSeq': 66,
          'sentComposerDrafts': {'chat/chat_1': 5},
          'conversations': [
            {
              'id': 'chat_1',
              'title': 'Current',
              'characterCardId': 'luna_default',
            },
            {
              'id': 'chat_2',
              'title': 'Other',
              'isPinned': true,
              'hasUnread': true,
            },
          ],
          'messagesByConversation': {
            'chat_1': [
              for (var i = 1; i <= 65; i++)
                {'id': 'msg_$i', 'text': 'Original $i', 'sender': 'user'},
            ],
            'chat_2': [
              {'id': 'msg_66', 'text': 'Other role', 'sender': 'user'},
            ],
          },
        }),
      );
      final loaded = (await LunaChatStorage.load())!;
      expect(await LunaChatStorage.save(loaded), isTrue);
      final originalCatalog = (jsonDecode(await history.readAsString()) as Map);
      expect(originalCatalog['version'], 2);
      expect((jsonDecode(await backup.readAsString()) as Map)['version'], 1);

      final updated = LunaChatHistorySnapshot(
        conversations: loaded.conversations,
        messagesByConversation: {
          ...loaded.messagesByConversation,
          'chat_1': [
            ...loaded.messagesByConversation['chat_1']!,
            const LunaChatMessage(
              id: 'msg_67',
              sender: LunaMessageSender.ai,
              text: 'Reply',
              replyToMessageId: 'msg_64',
            ),
          ],
        },
        activeConversationId: loaded.activeConversationId,
        conversationSeq: 2,
        messageSeq: 67,
        sentComposerDrafts: loaded.sentComposerDrafts,
      );
      expect(await LunaChatStorage.save(updated), isTrue);
      final nextCatalog =
          (jsonDecode(await history.readAsString()) as Map)['blocks'] as Map;
      final originalBlocks = originalCatalog['blocks'] as Map;
      expect(nextCatalog['chat_2'], originalBlocks['chat_2']);
      expect(
        (nextCatalog['chat_1'] as List).first,
        (originalBlocks['chat_1'] as List).first,
      );
      expect(
        (nextCatalog['chat_1'] as List).last,
        isNot((originalBlocks['chat_1'] as List).last),
      );
      LunaChatStorage.resetForTest();
      LunaChatStorage.storageDirOverride = storage.path;
      final restored = (await LunaChatStorage.load())!;
      expect(
        restored.messagesByConversation['chat_1']!.last.replyToMessageId,
        'msg_64',
      );
      expect(
        restored.messagesByConversation['chat_2']!.single.text,
        'Other role',
      );
      expect(restored.sentComposerDrafts, {'chat/chat_1': 5});
      expect(restored.conversations.last.isPinned, isTrue);
      expect(restored.conversations.last.hasUnread, isTrue);
    },
  );

  test(
    'indexes unfinished replies in both generations of v2 manifests',
    () async {
      final messages = [
        for (var i = 1; i <= 130; i++)
          LunaChatMessage(
            id: 'msg_$i',
            sender: i == 63 ? LunaMessageSender.user : LunaMessageSender.ai,
            replyTurnId: const {1, 63, 64, 65, 130}.contains(i)
                ? 'turn_1'
                : null,
            replyState: i == 63 ? LunaReplyState.pending : null,
            sentAtMs: i,
          ),
      ];
      final expected = [
        for (final message in messages)
          if (message.isUser || message.replyTurnId == null) message.id,
      ];
      expect(
        await LunaChatStorage.save(_snapshot('', messages: messages)),
        isTrue,
      );
      for (final oldManifest in [false, true]) {
        if (oldManifest) {
          final catalog = jsonDecode(await history.readAsString()) as Map;
          expect((catalog.remove('unfinishedAiByBlock') as Map).length, 3);
          await history.writeAsString(jsonEncode(catalog));
        }
        LunaChatStorage.resetForTest();
        LunaChatStorage.storageDirOverride = storage.path;
        final snapshot = (await LunaChatStorage.load())!;
        final reloaded = snapshot.messagesByConversation['chat_1']!;
        final indexed = LunaChatStorage.messagesForMemory(reloaded);
        expect(LunaChatStorage.decodedMessageBlocksForTest, 0);
        expect(indexed.length, expected.length);
        expect(indexed.last.id, expected.last);
        expect(LunaChatStorage.decodedMessageBlocksForTest, 1);
        expect(indexed.map((message) => message.id), expected);
        final restoredUser = indexed[61];
        expect(restoredUser.id, 'msg_63');
        expect(restoredUser.replyTurnId, isNull);
        expect(restoredUser.failedReplyGroupId, 'turn_1');
      }
    },
  );

  test('retains recovered pending user messages from a v1 history', () async {
    await history.parent.create(recursive: true);
    await history.writeAsString(
      jsonEncode({
        'version': 1,
        'conversations': [
          {'id': 'chat_1'},
        ],
        'messagesByConversation': {
          'chat_1': [
            {
              'id': 'msg_1',
              'sender': 'user',
              'replyTurnId': 'turn_1',
              'replyState': 'pending',
            },
            {'id': 'msg_2', 'sender': 'ai', 'replyTurnId': 'turn_1'},
            {'id': 'msg_3', 'sender': 'ai'},
          ],
        },
      }),
    );
    final loaded = (await LunaChatStorage.load())!;
    final indexed = LunaChatStorage.messagesForMemory(
      loaded.messagesByConversation['chat_1']!,
    );
    expect(indexed.map((message) => message.id), ['msg_1', 'msg_3']);
    expect(indexed.first.failedReplyGroupId, 'turn_1');
  });

  test(
    'preserves both unreadable snapshots and rejects subsequent saves',
    () async {
      expect(await LunaChatStorage.load(), isNull);
      await history.parent.create(recursive: true);
      await history.writeAsBytes([0xfe, 0xff]);
      await backup.writeAsString('{"version":1}');
      await expectLater(LunaChatStorage.load(), throwsFormatException);
      expect(
        await LunaChatStorage.save(_snapshot('new'), discardBackup: true),
        isFalse,
      );
      expect(await history.readAsBytes(), [0xfe, 0xff]);
      expect(await backup.readAsString(), '{"version":1}');
    },
  );

  test(
    'never replaces a future history version with an older backup',
    () async {
      expect(await LunaChatStorage.save(_snapshot('older')), isTrue);
      await history.rename(backup.path);
      await history.writeAsString('{"version":999}');
      await expectLater(LunaChatStorage.load(), throwsUnsupportedError);
      expect(await LunaChatStorage.save(_snapshot('new')), isFalse);
      expect(await history.readAsString(), '{"version":999}');
      expect(await _firstBlock(backup).readAsString(), contains('older'));
    },
  );

  test(
    'round-trips character card IDs and legacy history without one',
    () async {
      expect(await LunaChatStorage.save(_snapshot('legacy')), isTrue);
      expect(await history.readAsString(), isNot(contains('characterCardId')));
      final legacy = (await LunaChatStorage.load())!;
      expect(legacy.conversations.single.characterCardId, isNull);

      final linked = _snapshot('linked', characterCardId: 'card_42');
      expect(await LunaChatStorage.save(linked), isTrue);
      expect(
        (await LunaChatStorage.load())?.conversations.single.characterCardId,
        'card_42',
      );
    },
  );

  test(
    'retains a failed snapshot and backup policy for an explicit flush',
    () async {
      expect(await LunaChatStorage.save(_snapshot('old')), isTrue);
      expect(await LunaChatStorage.save(_snapshot('previous')), isTrue);

      final messages = <Object>[1];
      final snapshot = _snapshot(
        '',
        messages: messages.cast<LunaChatMessage>(),
      );
      expect(
        await LunaChatStorage.save(snapshot, discardBackup: true),
        isFalse,
      );
      expect(await _firstBlock(history).readAsString(), contains('previous'));
      expect(await _firstBlock(backup).readAsString(), contains('old'));

      messages[0] = const LunaChatMessage(
        id: 'msg_1',
        sender: LunaMessageSender.user,
        text: 'retained',
      );
      expect(await LunaChatStorage.flushPending(), isTrue);
      final restored = await LunaChatStorage.load();
      expect(
        restored?.messagesByConversation['chat_1']?.single.text,
        'retained',
      );
      expect(await backup.exists(), isFalse);
    },
  );

  test('drains a newer snapshot after an in-flight encoding failure', () async {
    expect(await LunaChatStorage.save(_snapshot('old')), isTrue);
    expect(await LunaChatStorage.save(_snapshot('previous')), isTrue);

    final invalid = _snapshot(
      'invalid',
      messages: <Object>[1].cast<LunaChatMessage>(),
    );
    final inFlight = LunaChatStorage.save(invalid, discardBackup: true);
    // Let the writer take the invalid snapshot before the next save queues.
    await Future<void>.value();
    final queued = LunaChatStorage.save(_snapshot('newest'));
    expect(identical(inFlight, queued), isTrue);
    expect(await queued, isTrue);
    expect(await _firstBlock(history).readAsString(), contains('newest'));
    expect(await backup.exists(), isFalse);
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

  test(
    'deleting history clears the previous snapshot even when writes coalesce',
    () async {
      expect(
        await LunaChatStorage.save(_snapshot('deleted conversation')),
        isTrue,
      );
      expect(
        await LunaChatStorage.save(_snapshot('deleted conversation revised')),
        isTrue,
      );
      expect(await backup.exists(), isTrue);
      final deleted = LunaChatStorage.save(_empty, discardBackup: true);
      final later = LunaChatStorage.save(_empty);
      expect(await deleted, isTrue);
      expect(await later, isTrue);
      expect(await backup.exists(), isFalse);
      expect(
        await history.readAsString(),
        isNot(contains('deleted conversation')),
      );
    },
  );
}
