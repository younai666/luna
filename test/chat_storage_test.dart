import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/widgets/luna_liquid_sidebar.dart';

const _empty = LunaChatHistorySnapshot(
  conversations: [],
  messagesByConversation: {},
  rollingSummaryByConversation: {},
  compactedTailStartByConversation: {},
  activeConversationId: null,
  conversationSeq: 1,
  messageSeq: 1,
);

LunaChatHistorySnapshot _snapshot(String text) => LunaChatHistorySnapshot(
  conversations: const [LunaConversationSummary(id: 'chat_1', title: 'Chat')],
  messagesByConversation: {
    'chat_1': [
      LunaChatMessage(id: 'msg_1', sender: LunaMessageSender.user, text: text),
    ],
  },
  rollingSummaryByConversation: const {},
  compactedTailStartByConversation: const {},
  activeConversationId: 'chat_1',
  conversationSeq: 1,
  messageSeq: 1,
);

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
      expect(await history.readAsString(), contains('most recent'));
      expect(await history.readAsString(), isNot(contains('intermediate')));
      await history.writeAsString('incomplete');
      final restored = await LunaChatStorage.load();
      expect(
        restored?.messagesByConversation['chat_1']?.single.text,
        'previous',
      );
      expect(await history.readAsString(), contains('previous'));
      expect(await LunaChatStorage.save(_snapshot('after recovery')), isTrue);
      expect(await backup.readAsString(), contains('previous'));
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
