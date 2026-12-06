import 'dart:async';

import 'package:clock/clock.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_typing_rhythm.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/reply_delivery.dart';

List<ReplyDeliveryTiming> plan(
  List<String> text, {
  ReplyAttention attention = ReplyAttention.regular,
  ReplyTypingRhythm rhythm = ReplyTypingRhythm.steady,
  int ready = 0,
  int result = 0,
  int notBefore = 0,
  bool credit = true,
}) => LunaLocalCadence.plan(
  bubbles: [
    for (final part in text) ReplyDeliveryBubble(text: part, recalled: false),
  ],
  attention: attention,
  rhythm: rhythm,
  readyToTypeMs: ready,
  resultReadyMs: result,
  notBeforeMs: notBefore,
  creditRequestTime: credit,
);

void main() {
  test('structured character cadence takes precedence over a recent chat', () {
    const gap = Duration(seconds: 15);
    for (final state in [
      ReplyAttention.busy,
      ReplyAttention.drowsy,
      ReplyAttention.reflective,
    ]) {
      expect(LunaLocalCadence.attention(gap, state), state);
    }
    expect(
      LunaLocalCadence.attention(gap, ReplyAttention.regular),
      ReplyAttention.engaged,
    );
  });

  test('notice, reading and photo inspection have separate budgets', () {
    final short = LunaLocalCadence.readingMs(ReplyAttention.engaged, 4, 0);
    final long = LunaLocalCadence.readingMs(ReplyAttention.engaged, 200, 0);
    final photo = LunaLocalCadence.readingMs(ReplyAttention.engaged, 4, 1);
    expect(short, greaterThan(1000));
    expect(long - short, greaterThan(4000));
    expect(photo - short, greaterThan(2000));
    expect(
      LunaLocalCadence.readingMs(ReplyAttention.busy, 4, 0),
      greaterThan(LunaLocalCadence.readingMs(ReplyAttention.regular, 4, 0)),
    );
  });

  test('busy fingers are quicker than sleepy ones and short additions breathe less', () {
    final text = ['我在听', '嗯', '但这件事我有一个问题想先和你商量一下'];
    final busy = plan(text, attention: ReplyAttention.busy);
    final drowsy = plan(text, attention: ReplyAttention.drowsy);
    expect(busy.first.deliverAtMs, lessThan(drowsy.first.deliverAtMs));
    expect(
      busy.last.typingAtMs - busy[1].deliverAtMs,
      greaterThan(busy[1].typingAtMs - busy.first.deliverAtMs),
    );
    final reflective = plan([
      text.last * 2,
    ], attention: ReplyAttention.reflective);
    expect(reflective.single.pauseAtMs, isNotNull);
    expect(
      reflective.single.resumeAtMs,
      lessThan(reflective.single.deliverAtMs),
    );
  });

  test('provider credit preserves the reading floor and a visible tail', () {
    final slow = plan(['先听我说完这件事'], ready: 2000, result: 3500);
    final fast = plan(['先听我说完这件事'], ready: 2000, result: 200);
    final verySlow = plan(['先听我说完这件事'], ready: 2000, result: 15000);
    expect(fast.single.typingAtMs, 2000);
    expect(slow.single.deliverAtMs, fast.single.deliverAtMs);
    expect(verySlow.single.deliverAtMs, 15620);
  });

  testWidgets(
    'a short preloaded followup shows typing just before its due time',
    (tester) async {
      final start = clock.now().millisecondsSinceEpoch;
      final timeline = plan(
        ['好'],
        ready: start,
        result: start,
        notBefore: start + 6000,
        credit: false,
      );
      final states = <bool>[];
      late final LunaTypingRhythm typing;
      typing = LunaTypingRhythm(
        () => states.add(typing.visible),
        nowMs: () => clock.now().millisecondsSinceEpoch,
      );
      var delivered = false;
      unawaited(
        typing.waitForDelivery(timeline.single).then((_) => delivered = true),
      );
      await tester.pump(const Duration(milliseconds: 5669));
      expect(states, isEmpty);
      await tester.pump(const Duration(milliseconds: 1));
      expect(states, [true]);
      await tester.pump(const Duration(milliseconds: 329));
      expect(delivered, isFalse);
      await tester.pump(const Duration(milliseconds: 1));
      expect(states, [true, false]);
      expect(delivered, isTrue);
    },
  );

  testWidgets('rejoining between due bubbles uses the original timestamps', (
    tester,
  ) async {
    final start = clock.now().millisecondsSinceEpoch;
    final states = <bool>[];
    late final LunaTypingRhythm typing;
    typing = LunaTypingRhythm(
      () => states.add(typing.visible),
      nowMs: () => clock.now().millisecondsSinceEpoch,
    );
    final overdue = ReplyDeliveryTiming(
      typingAtMs: start - 1000,
      deliverAtMs: start - 1,
    );
    await typing.waitForDelivery(overdue);
    expect(states, isEmpty);

    final later = ReplyDeliveryTiming(
      typingAtMs: start - 200,
      pauseAtMs: start - 50,
      resumeAtMs: start + 600,
      deliverAtMs: start + 1200,
    );
    var delivered = false;
    unawaited(typing.waitForDelivery(later).then((_) => delivered = true));
    await tester.pump(const Duration(milliseconds: 599));
    expect(states, isEmpty);
    await tester.pump(const Duration(milliseconds: 1));
    expect(states, [true]);
    expect(delivered, isFalse);
    await tester.pump(const Duration(milliseconds: 600));
    expect(states, [true, false]);
    expect(delivered, isTrue);
  });

  testWidgets('cancellation releases an awaiting delivery and its timer', (
    tester,
  ) async {
    final start = clock.now().millisecondsSinceEpoch;
    var delivered = false;
    final typing = LunaTypingRhythm(
      () {},
      nowMs: () => clock.now().millisecondsSinceEpoch,
    );
    unawaited(
      typing
          .waitForDelivery(
            ReplyDeliveryTiming(
              typingAtMs: start + 1000,
              deliverAtMs: start + 1700,
            ),
          )
          .then((_) => delivered = true),
    );
    typing.stop();
    await tester.pump(const Duration(seconds: 2));
    expect(delivered, isTrue);
    expect(typing.visible, isFalse);
  });
}
