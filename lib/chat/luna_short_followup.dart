part of '../luna_chat_engine.dart';

extension _LunaShortFollowup on LunaChatEngine {
  void _endFollowupChain() {
    _followupTimer?.cancel();
    _followupTimer = null;
    _resumeFollowup = null;
    _followupAnchor = null;
    _editingUntil = null;
  }

  void _invalidateFollowupView([String? cardId]) {
    _endFollowupChain();
    final turn = _replySessions[cardId ?? _openCardId]?.active;
    if (turn?.followup != null) _finishReply(turn!, null);
  }

  void _scheduleFollowup(_LunaReplyTurn turn) {
    final delay = turn.followupDelay;
    final session = turn.session;
    final card = session.cardId;
    final anchor = _followupAnchor;
    if (delay == null ||
        anchor == null ||
        !_foreground ||
        _openCardId != card ||
        session.activeInbox != null ||
        session.inboxQueue.isNotEmpty ||
        session.queue.isNotEmpty ||
        turn.followup?.wrapUp == true ||
        (turn.followup == null && turn.id != anchor)) {
      return;
    }
    final now = _nowMs();
    _followupStarted ??= now;
    if (turn.followup == null) _followupSustain = turn.sustain;
    final budget = _followupSustain ? 90 : 60;
    final limit = _followupSustain ? 10 : 3;
    final deadline = _followupStarted! + budget * 1000;
    final gap = delay.clamp(3, 10) * 1000 + _followupRounds * 200;
    final breatheUntil = now + 1800 + _followupRounds * 200;
    final leftAfterPreload = gap - (breatheUntil - now);
    if (now >= deadline || _followupRounds >= limit) return;
    void resume() {
      _followupTimer?.cancel();
      final tick = _nowMs();
      if (tick >= deadline) {
        _endFollowupChain();
        return;
      }
      final due = math.min(
        deadline,
        math.max(breatheUntil, _editingUntil ?? 0),
      );
      if (tick < due) {
        _followupTimer = Timer(Duration(milliseconds: due - tick), resume);
        return;
      }
      _resumeFollowup = null;
      _followupTimer = null;
      if (!_foreground ||
          _openCardId != card ||
          _followupAnchor != anchor ||
          session.active != null ||
          session.activeInbox != null ||
          session.inboxQueue.isNotEmpty ||
          session.queue.isNotEmpty) {
        return;
      }
      final elapsed = (tick - _followupStarted!) ~/ 1000;
      _followupRounds++;
      final followup =
          _LunaReplyTurn(
              session,
              turn.conversationId,
              'followup_${anchor}_$_followupRounds',
              useLiveApi: true,
              followup: ShortFollowupDto(
                elapsedSec: elapsed,
                budgetSec: budget,
                sustain: _followupSustain,
                wrapUp: deadline - tick <= 15000 || _followupRounds >= limit,
              ),
            )
            ..attention = turn.attention
            ..earliestBubbleMs = LunaChatEngine._epochMs() + leftAfterPreload
            ..systemPromptOverride = turn.systemPromptOverride;
      LunaDiagnostics.record(LunaEvent.followupTriggered);
      followup.deadlineTimer = Timer(
        Duration(seconds: budget),
        () {
          if (_isCurrentReply(followup)) {
            LunaDiagnostics.record(LunaEvent.followupTimedOut);
            _invalidateFollowupView();
          }
        },
      );
      _enqueueReply(followup);
    }

    _resumeFollowup = resume;
    resume();
  }
}
