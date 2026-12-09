import 'dart:async';
import 'dart:math' as math;

import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/reply_delivery.dart';

/// Drives the visible portions of an absolute delivery schedule. The wall
/// clock lets a paused isolate rejoin whichever portion is currently due.
class LunaTypingRhythm {
  LunaTypingRhythm(this.onTypingChanged, {required this.nowMs});

  final void Function() onTypingChanged;
  final int Function() nowMs;
  Timer? _timer;
  Completer<void>? _delivery;
  int? _deliverAtMs;
  bool _visible = false;

  bool get visible => _visible;
  bool get bubbleImminent =>
      _visible && _deliverAtMs != null && _deliverAtMs! - nowMs() < 1500;

  void beginReading(int readyAtMs) {
    _timer?.cancel();
    final delay = readyAtMs - nowMs();
    _setVisible(delay <= 0);
    if (delay > 0) {
      _timer = Timer(Duration(milliseconds: delay), () => _setVisible(true));
    }
  }

  Future<void> waitForDelivery(ReplyDeliveryTiming timing) {
    _timer?.cancel();
    final delivery = _delivery = Completer<void>();
    final due = _deliverAtMs = timing.deliverAtMs.toInt();
    final start = timing.typingAtMs.toInt();
    final pause = timing.pauseAtMs?.toInt();
    final resume = timing.resumeAtMs?.toInt();
    void advance() {
      final now = nowMs();
      if (now >= due) {
        stop();
        return;
      }
      final (typing, nextChange) = switch (now) {
        _ when now < start => (false, start),
        _ when pause != null && now < pause => (true, pause),
        _ when resume != null && now < resume => (false, resume),
        _ => (true, due),
      };
      _setVisible(typing);
      _timer = Timer(Duration(milliseconds: nextChange - now), advance);
    }

    advance();
    return delivery.future;
  }

  void stop() {
    _timer?.cancel();
    _timer = null;
    _deliverAtMs = null;
    _delivery?.complete();
    _delivery = null;
    _setVisible(false);
  }

  void _setVisible(bool value) {
    if (value == _visible) return;
    _visible = value;
    onTypingChanged();
  }
}

/// The app normally calls the Rust planner shared with Android headless jobs.
/// The same cadence is available to simulated chats when Rust is unavailable.
abstract final class LunaLocalCadence {
  static final _turn = RegExp('^[但…而]');
  static final _hesitation = RegExp('^(不过|但是|其实|算了|只是)');

  static bool _startsHesitation(String text) =>
      text.trimLeft().startsWith(_hesitation);

  static bool _naturalPause(
    ReplyAttention attention,
    String text,
    int characters,
    bool first,
  ) =>
      characters >= 4 && (_startsHesitation(text) || text.contains('…')) ||
      attention == ReplyAttention.reflective &&
          (characters >= 28 || first && characters >= 6) ||
      (attention == ReplyAttention.busy ||
              attention == ReplyAttention.drowsy) &&
          characters >= 26;

  static ReplyAttention attention(Duration? gap, [ReplyAttention? state]) {
    if (state != null && state != ReplyAttention.regular) return state;
    return gap != null && !gap.isNegative && gap <= const Duration(minutes: 3)
        ? ReplyAttention.engaged
        : ReplyAttention.regular;
  }

  static int readingMs(ReplyAttention attention, int characters, int photos) {
    final noticeAndThink = switch (attention) {
      ReplyAttention.engaged => 1100,
      ReplyAttention.regular => 1750,
      ReplyAttention.busy => 3150,
      ReplyAttention.drowsy => 2800,
      ReplyAttention.reflective => 2300,
    };
    return noticeAndThink +
        36 * math.min<int>(characters, 240) +
        12 * math.max<int>(0, characters - 240) +
        (photos == 0 ? 0 : 2200 + 750 * (photos - 1));
  }

  static List<ReplyDeliveryTiming> plan({
    required List<ReplyDeliveryBubble> bubbles,
    required ReplyAttention attention,
    required ReplyTypingRhythm rhythm,
    required int readyToTypeMs,
    required int resultReadyMs,
    required int notBeforeMs,
    required bool creditRequestTime,
  }) {
    final (charMs, tail, breath) = switch (attention) {
      ReplyAttention.engaged => (245, 4100, 0),
      ReplyAttention.regular => (330, 4800, 120),
      ReplyAttention.busy => (295, 4600, 300),
      ReplyAttention.drowsy => (505, 6900, 500),
      ReplyAttention.reflective => (365, 5400, 240),
    };
    var pauses = rhythm == ReplyTypingRhythm.singlePause ? 1 : 2;
    var previousEnd = readyToTypeMs;
    var afterRecall = false;
    final result = <ReplyDeliveryTiming>[];
    for (final (index, bubble) in bubbles.indexed) {
      final characters = bubble.text.runes.length;
      final raw = characters * charMs;
      final extra = math.max<int>(0, raw - 1800);
      final budget = characters == 0
          ? 520
          : math.min<int>(1800, raw) + tail * extra ~/ (tail + extra);
      final quiet = index == 0
          ? 0
          : 210 +
                breath +
                math.min<int>(35, characters) * 12 +
                (afterRecall ? 650 : 0) +
                (bubble.text.startsWith(_turn) || _startsHesitation(bubble.text)
                    ? 380
                    : 0) +
                (attention == ReplyAttention.busy && index % 3 == 2 ? 520 : 0);
      final natural =
          !bubble.recalled &&
          _naturalPause(attention, bubble.text, characters, index == 0);
      final pause =
          pauses > 0 &&
          (natural || rhythm != ReplyTypingRhythm.steady && characters >= 6);
      if (pause) pauses--;
      final earliestStart = previousEnd + quiet;
      final credit = index == 0 && creditRequestTime
          ? (resultReadyMs - earliestStart)
                .clamp(0, math.max<int>(0, budget - 620))
                .toInt()
          : 0;
      final remaining = budget - credit;
      final (typingMs, pauseOffset, pauseMs) = switch (pause) {
        false => (remaining, 0, 0),
        true when natural && index == 0 && characters <= 12 => (
          1200 + characters % 5 * 90 + 540 + characters % 4 * 70,
          1200 + characters % 5 * 90,
          1500 + characters % 5 * 110,
        ),
        true => (
          remaining,
          remaining ~/ 2,
          1260 + breath + characters % 11 * 45,
        ),
      };
      final start = index == 0
          ? math.max<int>(
              math.max<int>(earliestStart, resultReadyMs),
              notBeforeMs - typingMs - pauseMs,
            )
          : earliestStart;
      final due = start + typingMs + pauseMs;
      final pauseAt = pause ? start + pauseOffset : null;
      final recalledAt = bubble.recalled
          ? due + 1500 + math.min<int>(900, characters * 18)
          : null;
      result.add(
        ReplyDeliveryTiming(
          typingAtMs: start,
          deliverAtMs: due,
          pauseAtMs: pauseAt,
          resumeAtMs: pauseAt == null ? null : pauseAt + pauseMs,
          recallUntilMs: recalledAt,
        ),
      );
      previousEnd = recalledAt ?? due;
      afterRecall = bubble.recalled;
    }
    return result;
  }
}
