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
import 'package:luna/widgets/luna_liquid_sidebar.dart';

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
        rollingSummaryByConversation: const {},
        compactedTailStartByConversation: const {},
        activeConversationId: 'chat_40',
        conversationSeq: conversationCount,
        messageSeq: conversationCount * messagesPerConversation,
      );
      await LunaChatStorage.save(snapshot);
      await LunaChatStorage.load();
      await LunaChatStorage.save(snapshot);
      final file = File('${folder.path}/luna_core/chat_history.json');

      final reads = <Map<String, double>>[];
      final writes = <Map<String, double>>[];
      for (int i = 0; i < 7; i++) {
        reads.add(
          await _measure(() async {
            final result = await LunaChatStorage.load();
            expect(result?.messagesByConversation.length, conversationCount);
          }),
        );
        writes.add(
          await _measure(() async {
            await LunaChatStorage.save(snapshot);
            await LunaChatStorage.flushPending();
          }),
        );
      }
      // The test runner includes print output in its report.
      // ignore: avoid_print
      print(
        jsonEncode({
          'file_bytes': await file.length(),
          'reads': reads,
          'writes': writes,
        }),
      );
    },
  );
}
