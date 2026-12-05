import 'dart:async';
import 'dart:math' as math;

import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_typing_rhythm.dart';
import 'package:luna/src/rust/api/chat_completion.dart';

void main() {
  testWidgets(
    'local attention changes reading and typing independently of the provider',
    (tester) async {
      expect(
        LunaAttention.fromState('闲聊', '放松', const Duration(seconds: 30)),
        LunaAttention.engaged,
      );
      expect(LunaAttention.fromState('', '', null), LunaAttention.regular);
      expect(
        LunaAttention.fromState('开会', '', Duration.zero),
        LunaAttention.slow,
      );
      expect(
        LunaAttention.fromState('', '刚醒', Duration.zero),
        LunaAttention.slow,
      );
      expect(
        LunaAttention.fromState('闲聊', '', const Duration(hours: 2)),
        LunaAttention.slow,
      );
      int now() => tester.binding.clock.now().millisecondsSinceEpoch;
      for (final attention in LunaAttention.values) {
        final started = now();
        var shown = 0;
        final rhythm = LunaTypingRhythm(
          (v) {
            if (v) shown = now();
          },
          random: math.Random(7),
          nowMs: now,
        );
        rhythm.begin(readCharacters: 4, attention: attention);
        // Even an immediate network response must respect the remaining reading pause.
        final ready = rhythm.waitForBubble(characters: 2, reuseWaiting: true);
        await tester.pump(Duration(milliseconds: attention.minReadMs - 1));
        expect(shown, 0);
        await tester.pump(
          Duration(milliseconds: attention.maxReadMs - attention.minReadMs + 1),
        );
        expect(
          shown - started,
          inInclusiveRange(attention.minReadMs, attention.maxReadMs),
        );
        var completed = false;
        unawaited(ready.then((_) => completed = true));
        final end = shown + attention.charDelayMs * 2;
        if (end > now()) {
          await tester.pump(Duration(milliseconds: end - now() - 1));
          expect(completed, isFalse);
          await tester.pump(const Duration(milliseconds: 1));
        } else {
          await tester.pump();
        }
        expect(completed, isTrue);
        rhythm.stop();
      }
    },
  );

  testWidgets('default typing spends 330 ms per character on short bubbles', (
    tester,
  ) async {
    final rhythm = LunaTypingRhythm((_) {})..begin(readCharacters: 2);
    var delivered = false;
    unawaited(
      rhythm.waitForBubble(characters: 4).then((_) => delivered = true),
    );
    await tester.pump(const Duration(milliseconds: 1319));
    expect(delivered, isFalse);
    await tester.pump(const Duration(milliseconds: 1));
    expect(delivered, isTrue);
    rhythm.stop();
  });

  testWidgets('a quick reply at a high typing speed avoids a flash', (
    tester,
  ) async {
    final states = <bool>[];
    final rhythm = LunaTypingRhythm(states.add, random: math.Random(9))
      ..begin(readCharacters: 2);
    var ready = false;
    unawaited(
      rhythm
          .waitForBubble(typingMs: 100, characters: 2, reuseWaiting: true)
          .then((_) {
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

  testWidgets('an unresolved provider wait shows one continuous indicator', (
    tester,
  ) async {
    final states = <bool>[];
    final rhythm = LunaTypingRhythm(states.add, random: math.Random(9))
      ..begin(readCharacters: 16);
    await tester.pump(const Duration(seconds: 75));
    expect(states, [true]);
    rhythm.stop();
    final finished = states.toList();
    expect(finished.last, isFalse);
    await tester.pump(const Duration(seconds: 8));
    expect(states, finished);
  });

  testWidgets('steady delivery caps long typing and credits provider wait', (
    tester,
  ) async {
    final changes = <(int, bool)>[];
    int now() => tester.binding.clock.now().millisecondsSinceEpoch;
    final start = now();
    final rhythm = LunaTypingRhythm(
      (typing) => changes.add((now() - start, typing)),
      random: math.Random(9),
      nowMs: now,
    )..begin(readCharacters: 25);
    await tester.pump(const Duration(seconds: 3));
    expect(changes.map((change) => change.$2), [true]);
    int? deliveredAt;
    unawaited(
      rhythm
          .waitForBubble(
            typingMs: 117 * 500,
            characters: 117,
            reuseWaiting: true,
          )
          .then((_) {
            deliveredAt = now() - start;
            rhythm.bubbleDelivered();
          }),
    );
    await tester.pump(const Duration(seconds: 1));
    expect(deliveredAt, isNull);
    expect(changes.map((change) => change.$2), [true]);
    await tester.pump(const Duration(seconds: 3));
    expect(changes.map((change) => change.$2), [true, false]);
    expect(deliveredAt! - changes.first.$1, inInclusiveRange(5000, 6000));
  });

  testWidgets('a slow provider can cover the whole first bubble budget', (
    tester,
  ) async {
    int now() => tester.binding.clock.now().millisecondsSinceEpoch;
    final states = <bool>[];
    final rhythm = LunaTypingRhythm(
      states.add,
      random: math.Random(9),
      nowMs: now,
    )..begin(readCharacters: 16);
    await tester.pump(const Duration(seconds: 8));
    await rhythm.waitForBubble(
      typingMs: 150000,
      characters: 300,
      reuseWaiting: true,
    );
    rhythm.bubbleDelivered();
    expect(states, [true, false]);
  });

  testWidgets('later bubbles keep the short setting and cap very long text', (
    tester,
  ) async {
    int now() => tester.binding.clock.now().millisecondsSinceEpoch;
    final changes = <(int, bool)>[];
    final rhythm = LunaTypingRhythm(
      (typing) => changes.add((now(), typing)),
      random: math.Random(9),
      nowMs: now,
    );
    for (final (time, expected) in [
      (1000, 1000),
      (1800, 1800),
      (4500, inInclusiveRange(1801, 4499)),
      (500000, inInclusiveRange(5700, 6000)),
    ]) {
      var ready = false;
      unawaited(
        rhythm.waitForBubble(typingMs: time, characters: time ~/ 500).then((_) {
          ready = true;
          rhythm.bubbleDelivered();
        }),
      );
      await tester.pump(const Duration(milliseconds: 999));
      expect(ready, isFalse);
      await tester.pump(const Duration(seconds: 6));
      expect(ready, isTrue);
      expect(changes[changes.length - 2].$2, isTrue);
      expect(changes.last.$2, isFalse);
      expect(changes.last.$1 - changes[changes.length - 2].$1, expected);
    }
  });

  for (final (choice, budget) in [
    (ReplyTypingRhythm.singlePause, 1),
    (ReplyTypingRhythm.doublePause, 2),
  ]) {
    testWidgets('${choice.name} limits pauses across short bubbles', (
      tester,
    ) async {
      int now() => tester.binding.clock.now().millisecondsSinceEpoch;
      final changes = <(int, bool)>[];
      final rhythm = LunaTypingRhythm(
        (typing) => changes.add((now(), typing)),
        random: math.Random(9),
        nowMs: now,
      )..begin(readCharacters: 0);
      await tester.pump(const Duration(seconds: 14));
      expect(changes.map((change) => change.$2), [true]);
      rhythm.apply(choice);

      // The tiny first bubble spends none of the round's pause budget.
      await rhythm.waitForBubble(
        typingMs: 250,
        characters: 5,
        reuseWaiting: true,
      );
      rhythm.bubbleDelivered();
      for (var index = 0; index < 3; index++) {
        final start = changes.length;
        // Six graphemes still qualify at the fastest typing speed.
        unawaited(
          rhythm.waitForBubble(typingMs: 300, characters: 6).then((_) {
            rhythm.bubbleDelivered();
          }),
        );
        await tester.pump(const Duration(seconds: 6));
        final bubble = changes.sublist(start);
        if (index < budget) {
          expect(bubble.map((change) => change.$2), [true, false, true, false]);
          expect(bubble[2].$1 - bubble[1].$1, inInclusiveRange(1800, 3500));
        } else {
          expect(bubble, isEmpty);
        }
      }
      rhythm.stop();
    });
  }

  testWidgets('a long provider wait leaves both chosen pauses for delivery', (
    tester,
  ) async {
    int now() => tester.binding.clock.now().millisecondsSinceEpoch;
    final changes = <(int, bool)>[];
    final rhythm = LunaTypingRhythm(
      (typing) => changes.add((now(), typing)),
      random: math.Random(9),
      nowMs: now,
    )..begin(readCharacters: 0);
    await tester.pump(const Duration(seconds: 45));
    expect(changes.map((change) => change.$2), [true]);
    rhythm.apply(ReplyTypingRhythm.doublePause);
    unawaited(
      rhythm
          .waitForBubble(typingMs: 4000, characters: 8, reuseWaiting: true)
          .then((_) {
            rhythm.bubbleDelivered();
          }),
    );
    await tester.pump(const Duration(seconds: 10));
    expect(changes.map((change) => change.$2), [
      true,
      false,
      true,
      false,
      true,
      false,
    ]);
    for (final index in [1, 3]) {
      expect(
        changes[index + 1].$1 - changes[index].$1,
        inInclusiveRange(1800, 3500),
      );
    }
    rhythm.stop();
  });

  testWidgets('steady media waiting pauses once after a long wait', (
    tester,
  ) async {
    final states = <bool>[];
    final rhythm = LunaTypingRhythm(states.add, random: math.Random(9))
      ..begin(readCharacters: 1)
      ..apply(ReplyTypingRhythm.steady);
    await tester.pump(const Duration(milliseconds: 500));
    expect(states, [true]);
    rhythm.waitForMedia();
    await tester.pump(const Duration(seconds: 24));
    expect(states, [true]);
    await tester.pump(const Duration(seconds: 60));
    expect(states, [true, false, true]);
    rhythm.stop();
    await tester.pump(const Duration(seconds: 15));
    expect(states, [true, false, true, false]);
  });

  testWidgets('cancelling a hesitation releases delivery and leaves no timer', (
    tester,
  ) async {
    final states = <bool>[];
    final rhythm = LunaTypingRhythm(states.add, random: math.Random(9))
      ..begin(readCharacters: 0)
      ..apply(ReplyTypingRhythm.singlePause);
    var cancelled = false;
    unawaited(
      rhythm.waitForBubble(typingMs: 400, characters: 8).then((_) {
        cancelled = true;
      }),
    );
    await tester.pump(const Duration(seconds: 1));
    expect(states, [true, false]);
    rhythm.stop();
    await tester.pump(const Duration(seconds: 8));
    expect(cancelled, isTrue);
    expect(states, [true, false]);
  });

  testWidgets(
    'a replacement keeps typing visible and takes credit only for its own wait',
    (tester) async {
      int now() => tester.binding.clock.now().millisecondsSinceEpoch;
      final states = <bool>[];
      final rhythm = LunaTypingRhythm(
        states.add,
        random: math.Random(9),
        nowMs: now,
      )..begin(readCharacters: 8);
      await tester.pump(const Duration(seconds: 4));
      var oldDeliveryReleased = false;
      unawaited(
        rhythm
            .waitForBubble(typingMs: 10000, characters: 20, reuseWaiting: true)
            .then((_) {
              oldDeliveryReleased = true;
            }),
      );
      rhythm.stop(keepVisible: true);
      await tester.pump(const Duration(seconds: 5));
      expect(oldDeliveryReleased, isTrue);
      expect(states, [true]);

      rhythm.begin(readCharacters: 8);
      await tester.pump(const Duration(milliseconds: 200));
      var delivered = false;
      unawaited(
        rhythm
            .waitForBubble(typingMs: 1000, characters: 6, reuseWaiting: true)
            .then((_) {
              delivered = true;
              rhythm.bubbleDelivered();
            }),
      );
      await tester.pump(const Duration(milliseconds: 799));
      expect(delivered, isFalse);
      expect(states, [true]);
      await tester.pump(const Duration(milliseconds: 1));
      expect(delivered, isTrue);
      expect(states, [true, false]);
    },
  );

  testWidgets(
    'leaving during the replacement merge window clears the indicator',
    (tester) async {
      final states = <bool>[];
      final rhythm = LunaTypingRhythm(states.add, random: math.Random(9))
        ..begin(readCharacters: 0);
      await tester.pump(const Duration(milliseconds: 500));
      rhythm.stop(keepVisible: true);
      expect(states, [true]);
      rhythm.stop();
      expect(states, [true, false]);
    },
  );
}
