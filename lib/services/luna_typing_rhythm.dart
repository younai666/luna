import 'dart:async';
import 'dart:math' as math;

import 'package:luna/src/rust/api/chat_completion.dart';

enum _Phase { idle, reply, media, delivery }

class LunaTypingRhythm {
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
  int _waitingTypedMs = 0;
  int _bursts = 0;
  int _hesitations = 0;

  void begin({required int readCharacters}) {
    stop();
    _phase = _Phase.reply;
    final reading = math.min(readCharacters * 5, 360);
    _schedule(reading + _vary(175, 350), _startWaitingBurst);
  }

  void apply(ReplyTypingRhythm choice) {
    if (_phase == _Phase.idle) return;
    _hesitations = switch (choice) {
      ReplyTypingRhythm.steady => 0,
      ReplyTypingRhythm.singlePause => 1,
      ReplyTypingRhythm.doublePause => 2,
    };
  }

  void waitForMedia() {
    _setVisible(false);
    _phase = _Phase.media;
    _bursts = 0;
    _schedule(_vary(540, 980), _startWaitingBurst);
  }

  /// A bubble spends its full typing time. Only typing during this same text
  /// request can count toward the first bubble. Quiet time has its own timers.
  Future<void> waitForBubble({
    required int typingMs,
    bool reuseWaiting = false,
  }) {
    assert(_bubble == null);
    _cancelTimer();
    final continuing = reuseWaiting && _phase == _Phase.reply && _visible;
    if (!continuing) _setVisible(false);
    final credited = reuseWaiting
        ? _waitingTypedMs + (continuing ? _timeSinceChange : 0)
        : 0;
    _phase = _Phase.delivery;
    final remaining = typingMs - credited;
    if (remaining <= 0) return Future<void>.value();

    final bubble = _bubble = Completer<void>();
    if (_visible || _changedAtMs == null) {
      _compose(remaining);
    } else {
      final pause = math.max(0, _vary(390, 760) - _timeSinceChange);
      _schedule(pause, () => _compose(remaining));
    }
    return bubble.future;
  }

  void _compose(int remaining) {
    // Keep a very short remainder quiet so it cannot flash the pill.
    if (!_visible && remaining < 420) {
      _schedule(remaining, _completeBubble);
      return;
    }
    _setVisible(true);
    final hesitating = _hesitations > 0;
    final limit = hesitating ? _vary(2300, 3900) : _vary(4900, 7100);
    final slice = math.max(900, limit - _timeSinceChange);
    if (remaining < slice + 1300) {
      _schedule(remaining, _completeBubble);
      return;
    }
    if (hesitating) _hesitations--;
    _schedule(slice, () {
      _setVisible(false);
      _schedule(
        hesitating ? _vary(770, 1420) : _vary(440, 940),
        () => _compose(remaining - slice),
      );
    });
  }

  void bubbleDelivered() {
    _cancelTimer();
    _setVisible(false);
  }

  void stop({bool notify = true}) {
    _cancelTimer();
    _completeBubble();
    _phase = _Phase.idle;
    _bursts = 0;
    _hesitations = 0;
    _waitingTypedMs = 0;
    if (notify) _setVisible(false);
    _visible = false;
    _changedAtMs = null;
  }

  void _startWaitingBurst() {
    _bursts++;
    _setVisible(true);
    final duration = _phase == _Phase.media || _hesitations > 0
        ? _vary(760, 1360)
        : _vary(1180, 2150);
    _schedule(duration, _endWaitingBurst);
  }

  void _endWaitingBurst() {
    _setVisible(false);
    final media = _phase == _Phase.media;
    final hesitating = !media && _hesitations > 0;
    if (hesitating) _hesitations--;
    final quiet = media
        ? _vary(2700, 4900)
        : (hesitating ? _vary(1020, 1780) : _vary(740, 1260));
    final backoff = media
        ? math.min((_bursts - 1) * 1000, 5800)
        : math.min((_bursts - 1) * 520, 4200);
    _schedule(quiet + backoff, _startWaitingBurst);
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
    final bubble = _bubble;
    _bubble = null;
    bubble?.complete();
  }

  void _setVisible(bool value) {
    if (_visible == value) return;
    final now = _nowMs();
    if (_visible && _phase == _Phase.reply) {
      _waitingTypedMs += now - _changedAtMs!;
    }
    _visible = value;
    _changedAtMs = now;
    onTypingChanged(value);
  }

  static int Function() _monotonicClock() {
    final clock = Stopwatch()..start();
    return () => clock.elapsedMilliseconds;
  }
}
