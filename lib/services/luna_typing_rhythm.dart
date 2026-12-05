import 'dart:async';
import 'dart:math' as math;

import 'package:luna/src/rust/api/chat_completion.dart';

enum _Phase { idle, reply, media, delivery }

class LunaTypingRhythm {
  static const defaultCharDelayMs = 330;
  static const _linearTypingMs = 1800;
  static const _longBubbleTailMs = 4200;

  LunaTypingRhythm(
    this.onTypingChanged, {
    math.Random? random,
    int Function()? nowMs,
  }) : _random = random ?? math.Random(),
       _nowMs = nowMs ?? _monotonicClock();

  final void Function(bool) onTypingChanged;
  final math.Random _random;
  final int Function() _nowMs;
  Timer? _timer;
  Completer<void>? _bubble;
  _Phase _phase = _Phase.idle;
  bool _visible = false;
  int? _changedAtMs;
  int? _deliveryAtMs;
  bool get bubbleImminent =>
      _deliveryAtMs != null && _deliveryAtMs! - _nowMs() < 1500;
  ReplyTypingRhythm? _rhythm;
  int _hesitations = 0;
  bool _longWaitPauseUsed = false;

  void begin({required int readCharacters, bool immediately = false}) {
    final continuing = _phase == _Phase.idle && _visible;
    stop(keepVisible: continuing);
    _phase = _Phase.reply;
    if (immediately) {
      _showWaiting();
      return;
    }
    if (continuing) {
      // The indicator carried through the merge window, but only this
      // request's own wait counts toward its first bubble.
      _changedAtMs = _nowMs();
      return;
    }
    final reading = math.min(readCharacters * 5, 360);
    _schedule(reading + _vary(175, 350), _showWaiting);
  }

  void apply(ReplyTypingRhythm choice) {
    if (_phase != _Phase.reply || _rhythm != null) return;
    _rhythm = choice;
    _hesitations = switch (choice) {
      ReplyTypingRhythm.steady => 0,
      ReplyTypingRhythm.singlePause => 1,
      ReplyTypingRhythm.doublePause => 2,
    };
  }

  void waitForMedia() {
    _phase = _Phase.media;
    if (_visible) {
      _showWaiting();
    } else {
      _schedule(_vary(540, 980), _showWaiting);
    }
  }

  /// Credit visible typing during this request toward the first bubble.
  /// Longer bubbles add progressively less time to the visible typing budget.
  Future<void> waitForBubble({
    int? typingMs,
    required int characters,
    bool reuseWaiting = false,
  }) {
    assert(_bubble == null);
    typingMs ??= characters * defaultCharDelayMs;
    _cancelTimer();
    final credited = reuseWaiting && _phase == _Phase.reply && _visible
        ? _timeSinceChange
        : 0;
    _phase = _Phase.delivery;
    final pauses = characters <= 5 || typingMs <= 0
        ? 0
        : math.min(_hesitations, typingMs >= 1800 ? 2 : 1);
    // Reserve visible typing on both sides of a chosen pause, even if the
    // provider wait already covered this bubble's typing budget.
    final minimum = pauses == 0 ? 0 : (pauses + 1) * 320;
    final extra = typingMs - _linearTypingMs;
    // Keep the base speed for short bubbles, then approach six seconds
    // smoothly so a slower setting still matters for long messages.
    final budget = extra <= 0
        ? typingMs
        : _linearTypingMs +
              _longBubbleTailMs * extra ~/ (_longBubbleTailMs + extra);
    final remaining = math.max(minimum, budget - credited);
    if (remaining <= 0) return Future<void>.value();

    final bubble = _bubble = Completer<void>();
    if (!_visible && pauses == 0 && remaining < 420) {
      // Avoid flashing the pill for a very short, fast delivery.
      _deliveryAtMs = _nowMs() + remaining;
      _schedule(remaining, _completeBubble);
    } else if (_visible || _changedAtMs == null) {
      _compose(remaining, pauses);
    } else {
      final pause = math.max(0, _vary(390, 760) - _timeSinceChange);
      _schedule(pause, () => _compose(remaining, pauses));
    }
    return bubble.future;
  }

  void _compose(int remaining, int pauses) {
    _setVisible(true);
    if (pauses == 0) {
      _deliveryAtMs = _nowMs() + remaining;
      _schedule(remaining, _completeBubble);
      return;
    }

    final slice = (remaining * _vary(84, 116) / (100 * (pauses + 1))).round();
    _schedule(slice, () {
      _hesitations--;
      _setVisible(false);
      _schedule(
        _vary(1800, 3500),
        () => _compose(remaining - slice, pauses - 1),
      );
    });
  }

  void bubbleDelivered() {
    _cancelTimer();
    _setVisible(false);
  }

  void stop({bool keepVisible = false}) {
    _cancelTimer();
    _completeBubble();
    _phase = _Phase.idle;
    _rhythm = null;
    _hesitations = 0;
    _longWaitPauseUsed = false;
    if (!keepVisible) _setVisible(false);
    _changedAtMs = null;
  }

  void _showWaiting() {
    _cancelTimer();
    _setVisible(true);
    // The model's rhythm is unknown during the text request. A long media
    // wait can pause once after the model has confirmed a steady reply.
    if (_phase != _Phase.media ||
        _rhythm != ReplyTypingRhythm.steady ||
        _longWaitPauseUsed) {
      return;
    }
    _schedule(_vary(25000, 38000), () {
      _longWaitPauseUsed = true;
      _setVisible(false);
      _schedule(_vary(1800, 3500), _showWaiting);
    });
  }

  int get _timeSinceChange => _nowMs() - _changedAtMs!;

  int _vary(int min, int max) => min + _random.nextInt(max - min + 1);

  void _schedule(int ms, void Function() action) {
    _timer?.cancel();
    _timer = Timer(Duration(milliseconds: ms), action);
  }

  void _cancelTimer() {
    _timer?.cancel();
    _timer = null;
  }

  void _completeBubble() {
    _deliveryAtMs = null;
    final bubble = _bubble;
    _bubble = null;
    bubble?.complete();
  }

  void _setVisible(bool value) {
    if (_visible == value) return;
    final now = _nowMs();
    _visible = value;
    _changedAtMs = now;
    onTypingChanged(value);
  }

  static int Function() _monotonicClock() {
    final clock = Stopwatch()..start();
    return () => clock.elapsedMilliseconds;
  }
}
