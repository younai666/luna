import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_typing_rhythm.dart';
import 'package:luna/src/rust/api/chat_completion.dart';

void main() {
  testWidgets('steady choice releases a ready reply without a pause', (
    tester,
  ) async {
    final states = <bool>[];
    final rhythm = LunaTypingRhythm(states.add)..begin();
    var delivered = false;
    unawaited(rhythm.finish().then((_) => delivered = true));
    await tester.pump(const Duration(milliseconds: 130));
    expect(delivered, isFalse);

    rhythm.apply(ReplyTypingRhythm.steady);
    await tester.pump(const Duration(seconds: 2));
    expect(delivered, isTrue);
    expect(states, [true]);
  });

  testWidgets('late single pause survives an already ready reply', (
    tester,
  ) async {
    final states = <bool>[];
    final rhythm = LunaTypingRhythm(states.add)..begin();
    await tester.pump(const Duration(milliseconds: 400));
    var delivered = false;
    unawaited(rhythm.finish().then((_) => delivered = true));
    await tester.pump(const Duration(milliseconds: 140));
    rhythm.apply(ReplyTypingRhythm.singlePause);
    expect(states, [true, false]);

    await tester.pump(const Duration(milliseconds: 529));
    expect(states, [true, false]);
    expect(delivered, isFalse);
    await tester.pump(const Duration(milliseconds: 1));
    expect(states, [true, false, true]);
    expect(delivered, isFalse);
    await tester.pump(const Duration(milliseconds: 320));
    expect(delivered, isTrue);
  });

  testWidgets('two pauses show while waiting and an active pause can finish', (
    tester,
  ) async {
    final states = <bool>[];
    final rhythm = LunaTypingRhythm(states.add)
      ..begin()
      ..apply(ReplyTypingRhythm.doublePause);
    await tester.pump(const Duration(milliseconds: 459));
    expect(states, [true]);
    await tester.pump(const Duration(milliseconds: 1));
    expect(states, [true, false]);
    await tester.pump(const Duration(milliseconds: 530));
    expect(states, [true, false, true]);
    await tester.pump(const Duration(milliseconds: 960));
    expect(states, [true, false, true, false]);

    var delivered = false;
    unawaited(rhythm.finish().then((_) => delivered = true));
    await tester.pump(const Duration(milliseconds: 640));
    expect(states, [true, false, true, false, true]);
    expect(delivered, isFalse);
    await tester.pump(const Duration(milliseconds: 320));
    expect(delivered, isTrue);
  });

  testWidgets('a ready reply skips a second pause that has yet to start', (
    tester,
  ) async {
    final states = <bool>[];
    final rhythm = LunaTypingRhythm(states.add)
      ..begin()
      ..apply(ReplyTypingRhythm.doublePause);
    await tester.pump(const Duration(milliseconds: 1400));
    expect(states, [true, false, true]);

    var delivered = false;
    unawaited(rhythm.finish().then((_) => delivered = true));
    await tester.pump();
    expect(delivered, isTrue);
    await tester.pump(const Duration(seconds: 2));
    expect(states, [true, false, true]);
  });

  testWidgets('an overdue choice and a cancelled pause cannot resume typing', (
    tester,
  ) async {
    final states = <bool>[];
    final rhythm = LunaTypingRhythm(states.add)..begin();
    var delivered = false;
    unawaited(rhythm.finish().then((_) => delivered = true));
    await tester.pump(const Duration(milliseconds: 240));
    expect(delivered, isTrue);
    rhythm.apply(ReplyTypingRhythm.singlePause);
    await tester.pump(const Duration(seconds: 2));
    expect(states, [true]);

    rhythm
      ..begin()
      ..apply(ReplyTypingRhythm.doublePause);
    await tester.pump(const Duration(milliseconds: 460));
    var released = false;
    unawaited(rhythm.finish().then((_) => released = true));
    rhythm.stop();
    await tester.pump(const Duration(seconds: 2));
    expect(released, isTrue);
    expect(states, [true, true, false]);
  });
}
