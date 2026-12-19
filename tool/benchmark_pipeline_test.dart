// Opt-in offline Dart pipeline micro-benchmark (zero network, zero paid calls).
// Run manually:
//   flutter test --no-pub tool/benchmark_pipeline_test.dart --reporter expanded

import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:luna/luna_chat_engine.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_chat_storage.dart';

int _percentile(List<int> sorted, double p) {
  if (sorted.isEmpty) return 0;
  final index = ((sorted.length - 1) * p).round().clamp(0, sorted.length - 1);
  return sorted[index];
}

List<LunaChatMessage> _makeMessages(int size, {bool withTimestamps = false}) {
  final int baseMs = DateTime(2026, 12, 1, 9).millisecondsSinceEpoch;
  return List<LunaChatMessage>.generate(
    size,
    (int i) => LunaChatMessage(
      id: 'p$i',
      sender: i.isEven ? LunaMessageSender.user : LunaMessageSender.ai,
      sentAtMs: withTimestamps ? baseMs + i * 60000 : null,
      text: '第$i条合成消息：今天天气不错，顺便确认一下晚上的安排和要带的资料。',
      callId: i % 100 == 0 ? 'p$i' : null,
      replyDeferred: i == size - 1,
    ),
    growable: false,
  );
}

void main() {
  test('call_window_scaling_same_vs_fresh_list', () {
    for (final size in [5000, 20000, 50000]) {
      final rows = _makeMessages(size);
      final sameTimings = <int>[];
      for (var i = 0; i < 120; i++) {
        final sw = Stopwatch()..start();
        final window = LunaChatEngine.callWindow(rows, 'current', prefix: 17);
        sw.stop();
        if (i >= 20) sameTimings.add(sw.elapsedMicroseconds);
        expect(window.turns, hasLength(48));
      }
      sameTimings.sort();

      final freshTimings = <int>[];
      for (var i = 0; i < 35; i++) {
        final fresh = List<LunaChatMessage>.of(rows, growable: false);
        final sw = Stopwatch()..start();
        final window = LunaChatEngine.callWindow(fresh, 'current', prefix: 17);
        sw.stop();
        if (i >= 5) freshTimings.add(sw.elapsedMicroseconds);
        expect(window.turns, hasLength(48));
      }
      freshTimings.sort();

      stdout.writeln(
        jsonEncode({
          'bench': 'call_window_scaling',
          'rows': size,
          'same_list_median_us': _percentile(sameTimings, 0.5),
          'same_list_p95_us': _percentile(sameTimings, 0.95),
          'fresh_list_median_us': _percentile(freshTimings, 0.5),
          'fresh_list_p95_us': _percentile(freshTimings, 0.95),
        }),
      );
    }
  });

  test('call_turns_utf8_timestamps_tail48', () {
    final rows = _makeMessages(48, withTimestamps: true);
    final timings = <int>[];
    for (var i = 0; i < 220; i++) {
      final sw = Stopwatch()..start();
      final turns = LunaChatEngine.callTurns(rows, 'p0');
      sw.stop();
      if (i >= 20) timings.add(sw.elapsedMicroseconds);
      expect(turns, hasLength(47));
    }
    timings.sort();

    stdout.writeln(
      jsonEncode({
        'bench': 'call_turns_utf8_tail48',
        'median_us': _percentile(timings, 0.5),
        'p95_us': _percentile(timings, 0.95),
      }),
    );
  });

  test('private_chat_message_edit_diff', () {
    for (final size in [192, 512, 2000]) {
      final before = _makeMessages(size, withTimestamps: true);
      final appended = [
        ...before,
        const LunaChatMessage(
          id: 'tail_new',
          sender: LunaMessageSender.ai,
          text: '新增回复',
        ),
      ];
      final replacedLast = [
        ...before.sublist(0, size - 1),
        const LunaChatMessage(
          id: 'tail_mod',
          sender: LunaMessageSender.ai,
          text: '更新最后一条',
        ),
      ];
      final prepended = [
        for (var i = 0; i < 192; i++)
          LunaChatMessage(
            id: 'pre_$i',
            sender: i.isEven ? LunaMessageSender.user : LunaMessageSender.ai,
            text: '第$i条历史消息',
          ),
        ...before,
      ];

      Map<String, int> measure(List<LunaChatMessage> after) {
        final samples = <int>[];
        for (var i = 0; i < 220; i++) {
          final sw = Stopwatch()..start();
          LunaPrivateChatStorage.messageEdit('bench_chat', before, after);
          sw.stop();
          if (i >= 20) samples.add(sw.elapsedMicroseconds);
        }
        samples.sort();
        return {
          'median_us': _percentile(samples, 0.5),
          'p95_us': _percentile(samples, 0.95),
        };
      }

      stdout.writeln(
        jsonEncode({
          'bench': 'message_edit_diff',
          'rows': size,
          'noop': measure(before),
          'tail_append_1': measure(appended),
          'tail_replace_last_1': measure(replacedLast),
          'prepend_192': measure(prepended),
        }),
      );
    }
  });
}
