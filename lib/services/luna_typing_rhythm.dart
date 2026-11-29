import 'dart:async';

import 'package:luna/src/rust/api/chat_completion.dart';

enum _TypingPhase {
  inactive,
  firstTyping,
  waitingForChoice,
  pauseCycle,
  betweenPauses,
}

class LunaTypingRhythm {
  LunaTypingRhythm(this.onTypingChanged);

  static const _minimumTyping = Duration(milliseconds: 460);
  static const _lateChoiceWindow = Duration(milliseconds: 240);
  static const _firstPause = Duration(milliseconds: 530);
  static const _secondPause = Duration(milliseconds: 640);
  static const _minimumResumedTyping = Duration(milliseconds: 320);
  static const _waitForSecondPause = Duration(milliseconds: 640);

  final void Function(bool) onTypingChanged;
  _TypingPhase _phase = _TypingPhase.inactive;
  ReplyTypingRhythm? _choice;
  Timer? _phaseTimer;
  Timer? _lateChoiceTimer;
  Completer<void>? _delivery;

  void begin() {
    stop();
    _phase = _TypingPhase.firstTyping;
    onTypingChanged(true);
    _phaseTimer = Timer(_minimumTyping, () {
      if (_choice == null) {
        _phase = _TypingPhase.waitingForChoice;
      } else {
        _startPause(isFirst: true);
      }
    });
  }

  void apply(ReplyTypingRhythm rhythm) {
    if (_choice != null ||
        (_phase != _TypingPhase.firstTyping &&
            _phase != _TypingPhase.waitingForChoice)) {
      return;
    }
    if (rhythm == ReplyTypingRhythm.steady) {
      stop();
      return;
    }
    _choice = rhythm;
    _lateChoiceTimer?.cancel();
    _lateChoiceTimer = null;
    if (_phase == _TypingPhase.waitingForChoice) _startPause(isFirst: true);
  }

  /// Let an adopted pause show and resume before the first bubble arrives.
  Future<void> finish() async {
    if (_phase == _TypingPhase.inactive) return;
    if (_phase == _TypingPhase.betweenPauses) {
      stop();
      return;
    }
    final delivery = _delivery ??= Completer<void>();
    if (_choice == null) {
      _lateChoiceTimer ??= Timer(_lateChoiceWindow, stop);
    }
    await delivery.future;
  }

  void _startPause({required bool isFirst}) {
    _phase = _TypingPhase.pauseCycle;
    onTypingChanged(false);
    _phaseTimer = Timer(isFirst ? _firstPause : _secondPause, () {
      onTypingChanged(true);
      _phaseTimer = Timer(_minimumResumedTyping, () {
        if (_delivery != null ||
            !isFirst ||
            _choice != ReplyTypingRhythm.doublePause) {
          stop();
          return;
        }
        _phase = _TypingPhase.betweenPauses;
        _phaseTimer = Timer(
          _waitForSecondPause,
          () => _startPause(isFirst: false),
        );
      });
    });
  }

  void stop() {
    _phase = _TypingPhase.inactive;
    _choice = null;
    _phaseTimer?.cancel();
    _phaseTimer = null;
    _lateChoiceTimer?.cancel();
    _lateChoiceTimer = null;
    _delivery?.complete();
    _delivery = null;
  }
}
