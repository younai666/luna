// Set LUNA_SQLITE_BENCH_LIB to the Cargo-built Luna shared library, then run:
// flutter test --no-pub tool/benchmark_chat_storage_test.dart --reporter expanded
// Synthetic workload. This reports metrics rather than enforcing timing limits.
// This opt-in Flutter test lives outside the default test suite.

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show ExternalLibrary;
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/src/rust/api/private_chat.dart';
import 'package:luna/src/rust/frb_generated.dart';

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
      final library = Platform.environment['LUNA_SQLITE_BENCH_LIB'];
      if (library == null) {
        throw StateError(
          'Set LUNA_SQLITE_BENCH_LIB to the Luna shared library.',
        );
      }
      await RustLib.init(externalLibrary: ExternalLibrary.open(library));
      final db = await openPrivateChatDatabase(dataDir: folder.path);
      addTearDown(() async {
        db.dispose();
        RustLib.dispose();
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
      var seq = conversationCount * messagesPerConversation;
      await db.commit(
        batch: PrivateChatBatchDto(
          conversations: conversations.reversed
              .map(LunaPrivateChatStorage.conversationDto)
              .toList(),
          deletedIds: const [],
          edits: [
            for (final id in messages.keys)
              LunaPrivateChatStorage.messageEdit(id, const [], messages[id]!)!,
          ],
          state: LunaPrivateChatStorage.stateDto(
            'chat_40',
            conversationCount,
            seq,
          ),
          drafts: const [],
        ),
      );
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
      var last = messages['chat_40']!.last;
      for (int i = 0; i < 7; i++) {
        reads.add(
          await _measure(() async {
            final catalog = await db.catalog();
            expect(catalog.conversations, hasLength(conversationCount));
            final page = await db.page(conversationId: 'chat_40', limit: 64);
            expect(page.messages.last.id, last.id);
          }),
        );
        final wal = File('${files.path}/private_chat.sqlite3-wal');
        final before = await wal.length();
        final next = LunaChatMessage(
          id: 'msg_${++seq}',
          sender: LunaMessageSender.user,
          text: body,
        );
        writes.add(
          await _measure(() async {
            await db.commit(
              batch: PrivateChatBatchDto(
                conversations: const [],
                deletedIds: const [],
                edits: [
                  LunaPrivateChatStorage.messageEdit(
                    'chat_40',
                    [last],
                    [last, next],
                  )!,
                ],
                state: LunaPrivateChatStorage.stateDto(
                  'chat_40',
                  conversationCount,
                  seq,
                ),
                drafts: const [],
              ),
            );
          }),
        );
        last = next;
        writeBytes.add(await wal.length() - before);
      }
      // The test runner includes print output in its report.
      // ignore: avoid_print
      print(
        jsonEncode({
          'committed_bytes': (committedFiles()).values.fold(
            0,
            (total, file) => total + file.bytes,
          ),
          'wal_growth_bytes': writeBytes,
          'reads': reads,
          'writes': writes,
        }),
      );
    },
  );
}
