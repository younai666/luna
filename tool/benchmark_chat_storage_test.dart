// Run with: flutter test --no-pub tool/benchmark_chat_storage_test.dart --reporter expanded
// Synthetic workload. This reports metrics rather than enforcing timing limits.
// This opt-in Flutter test lives outside the default test suite.
// ignore_for_file: invalid_use_of_visible_for_testing_member

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_chat_storage.dart';

Future<Map<String, double>> _measure(Future<void> Function() action) async {
  const int periodUs = 5000;
  final clock = Stopwatch()..start();
  int lastTick = clock.elapsedMicroseconds;
  int maxDelay = 0;
  final timer = Timer.periodic(const Duration(microseconds: periodUs), (_) {
    final int now = clock.elapsedMicroseconds;
    maxDelay = math.max(maxDelay, now - lastTick - periodUs);
    lastTick = now;
  });
  try {
    await Future<void>.delayed(const Duration(milliseconds: 20));
    maxDelay = 0;
    lastTick = clock.elapsedMicroseconds;
    final int start = lastTick;
    await action();
    final int wallUs = clock.elapsedMicroseconds - start;
    await Future<void>.delayed(const Duration(milliseconds: 10));
    return {
      'wall_ms': wallUs / 1000,
      'max_event_loop_delay_ms': maxDelay / 1000,
    };
  } finally {
    timer.cancel();
  }
}

void main() {
  test(
    'report synthetic large-history load and save event-loop delay',
    () async {
      final folder = await Directory.systemTemp.createTemp(
        'luna_history_bench_',
      );
      LunaChatStorage.storageDirOverride = folder.path;
      addTearDown(() async {
        LunaChatStorage.resetForTest();
        await folder.delete(recursive: true);
      });

      const int conversationCount = 40;
      const int messagesPerConversation = 500;
      final messages = <String, List<LunaChatMessage>>{};
      final conversations = <LunaConversationSummary>[];
      final String body =
          'Synthetic Luna fixture, not a real conversation. ' * 8;
      for (int i = 0; i < conversationCount; i++) {
        final String id = 'chat_${i + 1}';
        conversations.add(LunaConversationSummary(id: id, title: 'Fixture $i'));
        messages[id] = List<LunaChatMessage>.generate(
          messagesPerConversation,
          (int j) => LunaChatMessage(
            id: 'msg_${i * messagesPerConversation + j + 1}',
            sender: j.isEven ? LunaMessageSender.user : LunaMessageSender.ai,
            text: body,
          ),
          growable: false,
        );
      }
      final snapshot = LunaChatHistorySnapshot(
        conversations: conversations,
        messagesByConversation: messages,
        activeConversationId: 'chat_40',
        conversationSeq: conversationCount,
        messageSeq: conversationCount * messagesPerConversation,
      );
      await LunaChatStorage.save(snapshot);
      await LunaChatStorage.load();
      await LunaChatStorage.save(snapshot);
      final files = Directory(
        [folder.path, 'luna_core'].join(Platform.pathSeparator),
      );
      Map<String, ({int bytes, DateTime modified})> committedFiles() {
        return {
          for (final file in files.listSync(recursive: true).whereType<File>())
            if (!file.path.endsWith('.tmp'))
              file.path: (
                bytes: file.lengthSync(),
                modified: file.lastModifiedSync(),
              ),
        };
      }

      final reads = <Map<String, double>>[];
      final writes = <Map<String, double>>[];
      final writeBytes = <int>[];
      var current = snapshot;
      for (int i = 0; i < 7; i++) {
        reads.add(
          await _measure(() async {
            final result = await LunaChatStorage.load();
            expect(result?.messagesByConversation.length, conversationCount);
          }),
        );
        final before = committedFiles();
        final seq = current.messageSeq + 1;
        final updated = LunaChatHistorySnapshot(
          conversations: current.conversations,
          messagesByConversation: {
            ...current.messagesByConversation,
            'chat_40': [
              ...current.messagesByConversation['chat_40']!,
              LunaChatMessage(
                id: 'msg_$seq',
                sender: LunaMessageSender.user,
                text: body,
              ),
            ],
          },
          activeConversationId: current.activeConversationId,
          conversationSeq: current.conversationSeq,
          messageSeq: seq,
        );
        writes.add(
          await _measure(() async {
            expect(await LunaChatStorage.save(updated), isTrue);
            expect(await LunaChatStorage.flushPending(), isTrue);
          }),
        );
        current = updated;
        final after = committedFiles();
        writeBytes.add(
          after.entries.fold(
            0,
            (total, entry) => before[entry.key] == entry.value
                ? total
                : total + entry.value.bytes,
          ),
        );
      }
      // The test runner includes print output in its report.
      // ignore: avoid_print
      print(
        jsonEncode({
          'committed_bytes': (committedFiles()).values.fold(
            0,
            (total, file) => total + file.bytes,
          ),
          'write_bytes': writeBytes,
          'reads': reads,
          'writes': writes,
        }),
      );
    },
  );
}
