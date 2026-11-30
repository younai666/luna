import 'dart:async';
import 'dart:math' as math;

import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_typing_rhythm.dart';
import 'package:luna/src/rust/api/chat_completion.dart';

void main() {
  testWidgets('a quick reply at a high typing speed avoids a flash', (
    tester,
  ) async {
    final states = <bool>[];
    final rhythm = LunaTypingRhythm(states.add, random: math.Random(9))
      ..begin(readCharacters: 2);
    var ready = false;
    unawaited(
      rhythm.waitForBubble(typingMs: 100, reuseWaiting: true).then((_) {
        ready = true;
        rhythm.bubbleDelivered();
      }),
    );
    await tester.pump(const Duration(milliseconds: 99));
    expect(ready, isFalse);
    await tester.pump(const Duration(milliseconds: 1));
    expect(ready, isTrue);
    expect(states, isEmpty);
  });

  testWidgets('a slow provider has more than one quiet interval', (
    tester,
  ) async {
    final states = <bool>[];
    final rhythm = LunaTypingRhythm(states.add, random: math.Random(9))
      ..begin(readCharacters: 16);
    await tester.pump(const Duration(seconds: 12));
    expect(states.take(5), [true, false, true, false, true]);
    rhythm.stop();
    final finished = states.toList();
    expect(finished.last, isFalse);
    await tester.pump(const Duration(seconds: 8));
    expect(states, finished);
  });

  testWidgets('60 characters at 2 per second require 30 active seconds', (
    tester,
  ) async {
    final changes = <(int, bool)>[];
    int now() => tester.binding.clock.now().millisecondsSinceEpoch;
    final start = now();
    final rhythm = LunaTypingRhythm(
      (typing) => changes.add((now() - start, typing)),
      random: math.Random(9),
      nowMs: now,
    )..begin(readCharacters: 0);
    await tester.pump(const Duration(milliseconds: 600));
    expect(changes.map((change) => change.$2), [true]);
    int? deliveredAt;
    unawaited(
      rhythm.waitForBubble(typingMs: 60 * 500, reuseWaiting: true).then((_) {
        deliveredAt = now() - start;
        rhythm.bubbleDelivered();
      }),
    );
    await tester.pump(const Duration(milliseconds: 29399));
    expect(deliveredAt, isNull);
    await tester.pump(const Duration(seconds: 14));
    expect(deliveredAt, greaterThan(30000));
    var activeMs = 0;
    for (var i = 0; i < changes.length; i += 2) {
      expect(changes[i].$2, isTrue);
      expect(changes[i + 1].$2, isFalse);
      activeMs += changes[i + 1].$1 - changes[i].$1;
    }
    expect(changes.length, greaterThan(4));
    expect(activeMs, 30000);
  });

  testWidgets('every later bubble has its own full typing budget', (
    tester,
  ) async {
    int now() => tester.binding.clock.now().millisecondsSinceEpoch;
    final start = now();
    final changes = <(int, bool)>[];
    final rhythm = LunaTypingRhythm(
      (typing) => changes.add((now() - start, typing)),
      random: math.Random(9),
      nowMs: now,
    );
    for (final time in [1000, 3000, 4500]) {
      var ready = false;
      unawaited(
        rhythm.waitForBubble(typingMs: time).then((_) {
          ready = true;
          rhythm.bubbleDelivered();
        }),
      );
      await tester.pump(Duration(milliseconds: time - 1));
      expect(ready, isFalse);
      await tester.pump(const Duration(milliseconds: 900));
      expect(ready, isTrue);
      expect(changes[changes.length - 2].$2, isTrue);
      expect(changes.last.$2, isFalse);
      expect(changes.last.$1 - changes[changes.length - 2].$1, time);
    }
  });

  testWidgets('the model can choose an earlier pause in a long bubble', (
    tester,
  ) async {
    final steady = <bool>[];
    final hesitant = <bool>[];
    final a = LunaTypingRhythm(steady.add, random: math.Random(9))
      ..begin(readCharacters: 0);
    final b = LunaTypingRhythm(hesitant.add, random: math.Random(9))
      ..begin(readCharacters: 0)
      ..apply(ReplyTypingRhythm.singlePause);
    unawaited(a.waitForBubble(typingMs: 10000, reuseWaiting: true));
    unawaited(b.waitForBubble(typingMs: 10000, reuseWaiting: true));
    await tester.pump(const Duration(milliseconds: 4100));
    expect(steady, [true]);
    expect(hesitant.take(2), [true, false]);
    a.stop();
    b.stop();
    await tester.pump(const Duration(seconds: 15));
    expect(steady, [true, false]);
    expect(hesitant.last, isFalse);
  });

  testWidgets(
    'media waiting leaves quiet periods and cancellation ends delivery',
    (tester) async {
      final states = <bool>[];
      final rhythm = LunaTypingRhythm(states.add, random: math.Random(9))
        ..begin(readCharacters: 1);
      await tester.pump(const Duration(milliseconds: 500));
      expect(states, [true]);
      rhythm.waitForMedia();
      await tester.pump(const Duration(milliseconds: 1000));
      expect(states, [true, false, true]);
      await tester.pump(const Duration(milliseconds: 1400));
      expect(states, [true, false, true, false]);
      var canceled = false;
      unawaited(
        rhythm.waitForBubble(typingMs: 12000).then((_) => canceled = true),
      );
      rhythm.stop();
      await tester.pump(const Duration(seconds: 15));
      expect(canceled, isTrue);
      expect(states, [true, false, true, false]);
    },
  );
}
