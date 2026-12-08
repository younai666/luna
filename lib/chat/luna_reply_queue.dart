part of '../luna_chat_engine.dart';

class _LunaReplySession {
  _LunaReplySession(this.cardId, this.typing, this.inboxTyping);

  final String cardId;
  final LunaTypingRhythm typing;
  final LunaTypingRhythm inboxTyping;
  final queue = <_LunaReplyTurn>[];
  final inboxQueue = <_LunaReplyTurn>[];
  _LunaReplyTurn? active;
  _LunaReplyTurn? activeInbox;
  _LunaReplyTurn? merging;
  bool observingNativeJob = false;
  Timer? mergeSendTimer;
  Timer? mergeTypingTimer;
  Timer? mergeLimitTimer;
  LunaChatMessage? recallPreview;
  ({String messageId, String emoji})? reactionPreview;

  bool get isTyping => (activeInbox == null ? typing : inboxTyping).visible;
}

class _LunaReplyTurn {
  _LunaReplyTurn(
    this.session,
    this.conversationId,
    this.id, {
    required this.useLiveApi,
    this.followup,
    this.fromInbox = false,
  });

  final _LunaReplySession session;
  final String conversationId;
  final String id;
  final bool useLiveApi;
  final ShortFollowupDto? followup;
  final bool fromInbox;
  LunaTypingRhythm get typing =>
      fromInbox ? session.inboxTyping : session.typing;
  int? followupDelay;
  ReplyAttention attention = ReplyAttention.regular;
  int? readyToTypeMs;
  Future<void>? reading;
  int readingRevision = 0;
  int? userSentAtMs;
  ReplyTypingRhythm rhythm = ReplyTypingRhythm.steady;
  int? earliestBubbleMs;
  Timer? deadlineTimer;
  int? requestId;
  Timer? segmentTimer;
  Completer<void>? segmentWait;
  String? checkinDelivery;
  bool sustain = false;
  String? systemPromptOverride;
  // Short followups have no user bubble to own a durable pending reply.
  // Keep their draft here until each bubble is actually delivered.
  List<LunaChatMessage> pendingBubbles = const [];
  bool stopAfterBubble = false;
  int? responseStatus;
  int? responseLatencyMs;
  String? detachedJobId;
  String? inboxEventId;
  bool retry = false;
  bool stagedFromInbox = false;
  LunaEvent? detachedErrorEvent;
}

class _LunaReplyFailure implements Exception {
  const _LunaReplyFailure(this.event);

  final LunaEvent event;
}

extension _LunaReplyQueue on LunaChatEngine {
  void _stopActiveReply(_LunaReplyTurn turn) {
    final session = turn.session;
    if (turn.fromInbox) {
      session.activeInbox = null;
    } else {
      session.active = null;
    }
    turn.deadlineTimer?.cancel();
    if (turn.detachedJobId == null) {
      LunaRustBridge.cancelRequest(turn.requestId);
    }
    turn.segmentTimer?.cancel();
    turn.segmentWait?.complete();
    if (turn.detachedJobId case final job?) _signalDetachedResult(job);
    session.recallPreview = null;
    session.reactionPreview = null;
    turn.typing.stop();
    _refreshTopPillForCurrentRole();
  }

  void _clearMergeWindow(_LunaReplySession session) {
    session.mergeSendTimer?.cancel();
    session.mergeSendTimer = null;
    session.mergeTypingTimer?.cancel();
    session.mergeTypingTimer = null;
    session.mergeLimitTimer?.cancel();
    session.mergeLimitTimer = null;
    session.merging = null;
  }

  void _finishMergeWindow(_LunaReplySession session) {
    _clearMergeWindow(session);
    _drainReplyQueue(session);
  }

  void _cancelPendingReply(String cardId, {bool cancelDetached = true}) {
    final session = _replySessions.remove(cardId);
    if (session == null) return;
    _clearMergeWindow(session);
    session.queue.clear();
    session.inboxQueue.clear();
    if (session.active case final turn?) {
      if (cancelDetached) {
        _cancelUnfinishedReply(turn);
      } else {
        _stopActiveReply(turn);
      }
    }
    if (session.activeInbox case final turn?) _stopActiveReply(turn);
    session.typing.stop();
  }

  void _cancelUnfinishedReply(_LunaReplyTurn turn) {
    _stopActiveReply(turn);
    if (turn.detachedJobId case final job?) {
      LunaRustBridge.cancelRequest(turn.requestId);
      runLunaDetached(
        LunaBackgroundBridge.cancelDetachedJob(job),
        LunaEvent.backgroundFailed,
      );
    }
  }

  ChatInteractionContextDto _replyInteractionContext(
    List<LunaChatMessage> history,
    _LunaReplyTurn turn, {
    required List<StickerMediaDto> currentStickers,
  }) {
    int? lastRecall;
    int turnsSinceRecall = 0;
    int currentBubbles = 0;
    String? currentMessageId;
    bool currentHasPhotos = false;
    int consecutiveReactions = 0;
    bool countReactions = true;
    bool inUserTurn = false;
    String? previousGroup;
    String? feedbackMessageId;
    String? previousAiStickerId;
    // Only the immediately preceding reply can earn feedback. A later
    // unrelated conversation about likes or dislikes cannot affect its image.
    for (final message in history.reversed) {
      if (message.replyTurnId == turn.id && message.isUser) {
        feedbackMessageId ??= message.id;
        continue;
      }
      if (feedbackMessageId == null || message.replyDeferred) continue;
      if (message.isUser) break;
      if (message.sticker?.stickerId case final id? when !message.isRecalled) {
        previousAiStickerId = id;
        break;
      }
    }
    for (final message in history.reversed) {
      if (!message.isUser) {
        lastRecall ??= message.recall?.atMs;
        inUserTurn = false;
        continue;
      }
      final isCurrent = message.replyTurnId == turn.id;
      if (isCurrent) {
        currentBubbles++;
        currentMessageId = message.id;
        currentHasPhotos |= message.visualAttachmentCount > 0;
      }
      final group = message.replyTurnId ?? message.replyGroupId;
      if (inUserTurn &&
          group == previousGroup &&
          (group != null || !message.hasReaction)) {
        continue;
      }
      inUserTurn = true;
      previousGroup = group;
      if (lastRecall == null) turnsSinceRecall++;
      if (!isCurrent && countReactions) {
        if (message.hasReaction) consecutiveReactions++;
        countReactions = message.hasReaction && consecutiveReactions < 2;
      }
      if (lastRecall != null && !countReactions) break;
    }
    return ChatInteractionContextDto(
      shortFollowup: turn.followup,
      singleUserMessageId: currentBubbles == 1 ? currentMessageId : null,
      consecutiveReactions: consecutiveReactions,
      lastRecallAtMs: lastRecall,
      userTurnsSinceRecall: currentHasPhotos ? null : turnsSinceRecall,
      currentStickers: currentStickers.isEmpty ? null : currentStickers,
      previousAiStickerId: previousAiStickerId,
      stickerFeedbackMessageId: feedbackMessageId,
    );
  }

  Set<String> _supersedeUnshownReply(
    _LunaReplySession session,
    List<LunaChatMessage> history,
  ) {
    final active = session.active;
    if (active == null) return const <String>{};
    if (active.followup != null && session.typing.bubbleImminent) {
      active.stopAfterBubble = true;
      return const <String>{};
    }
    if (active.followup == null &&
        history.any(
          (m) => !m.isUser && !m.replyDeferred && m.replyTurnId == active.id,
        )) {
      return const <String>{};
    }

    final replaced = {active.id};
    session.queue.removeWhere((turn) {
      if (turn.stagedFromInbox) return false;
      replaced.add(turn.id);
      return true;
    });
    if (replaced.contains(session.merging?.id)) _clearMergeWindow(session);
    _cancelUnfinishedReply(active);
    return replaced;
  }

  void _enqueueReply(
    _LunaReplyTurn turn, {
    bool mergeSends = false,
    bool replacesActive = false,
  }) {
    final session = turn.session;
    if (!identical(session.merging, turn)) {
      session.queue.insert(replacesActive ? 0 : session.queue.length, turn);
      if (mergeSends) {
        _clearMergeWindow(session);
        session.merging = turn;
        session.mergeLimitTimer = Timer(
          LunaChatEngine._mergeSendLimit,
          () => _finishMergeWindow(session),
        );
      }
    }
    if (mergeSends) {
      session.mergeSendTimer?.cancel();
      session.mergeTypingTimer?.cancel();
      session.mergeTypingTimer = null;
      session.mergeSendTimer = Timer(LunaChatEngine._mergeSendDelay, () {
        session.mergeSendTimer = null;
        if (session.mergeTypingTimer == null) _finishMergeWindow(session);
      });
    }
    _drainReplyQueue(session);
  }

  void _drainReplyQueue(_LunaReplySession session) {
    if (_disposed ||
        !_historyHydrated ||
        session.activeInbox != null ||
        session.active != null ||
        session.queue.isEmpty ||
        identical(session.queue.first, session.merging)) {
      return;
    }
    final turn = session.active = session.queue.removeAt(0);
    unawaited(_runReply(turn));
  }

  void _drainInboxQueue(_LunaReplySession session) {
    if (_disposed ||
        !_historyHydrated ||
        session.activeInbox != null ||
        session.inboxQueue.isEmpty) {
      return;
    }
    final turn = session.activeInbox = session.inboxQueue.removeAt(0);
    if (session.active?.followup != null) {
      _invalidateFollowupView(session.cardId);
    }
    _refreshTopPillForCurrentRole();
    unawaited(_runReply(turn));
  }

  Future<void> _runReply(_LunaReplyTurn turn) async {
    final conversationId = turn.conversationId;
    LunaEvent? failure;
    try {
      final cardId = turn.session.cardId;
      final history = _messagesByConversation[conversationId]!;
      final isStaged = history.any(
        (message) => !message.isUser && message.replyTurnId == turn.id,
      );
      if (!isStaged && !turn.stagedFromInbox) {
        final owner = history.lastIndexWhere(
          (message) => message.isUser && message.replyTurnId == turn.id,
        );
        if (turn.useLiveApi) {
          final card = LunaRustBridge.characterCard(cardId);
          if (card == null) {
            throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
          }
          final throughUser = turn.followup == null
              ? history.take(owner + 1)
              : history;
          final first = history.indexWhere(
            (message) => message.isUser && message.replyTurnId == turn.id,
          );
          final previous = first < 0
              ? null
              : history
                    .take(first)
                    .where((message) => !message.replyDeferred)
                    .lastOrNull;
          final timeContext = first < 0
              ? null
              : ChatTimeContextDto(
                  isFirstTurn: previous == null,
                  currentMessageAt: LunaChatEngine._messageTime(history[first]),
                  previousMessageAt: LunaChatEngine._messageTime(previous),
                  currentUserText: [
                    for (final message in throughUser.skip(first))
                      if (message.isUser &&
                          !message.isRecalled &&
                          message.replyTurnId == turn.id)
                        message.text,
                  ].join('\n'),
                );
          await _dispatchLiveCompletion(
            turn: turn,
            card: card,
            timeContext: timeContext,
            allMessages: [
              for (final message in throughUser)
                if (message.replyTurnId == turn.id ||
                    (message.replyTurnId == null &&
                        message.replyState != LunaReplyState.failed))
                  message,
            ],
          );
        } else {
          final user = history[owner];
          if (turn.readyToTypeMs == null) {
            await _beginTurnReading(
              turn,
              sentAtMs: LunaChatEngine._epochMs(),
              characters: user.text.runes.length,
              photos: user.visualAttachmentCount,
              gap: null,
            );
            if (!_isCurrentReply(turn)) return;
          }
          final reply = user.hasSticker
              ? '收到你的表情包啦。'
              : _buildSimulatedReply(
                  LunaOutgoingMessage(text: user.text, photos: user.photos),
                );
          _stageReply(turn, [(text: reply, quoteId: null)]);
        }
      }
      if (!_isCurrentReply(turn)) return;
      await _deliverReplySegments(turn);
    } on _LunaReplyFailure catch (error) {
      failure = error.event;
    } on TimeoutException {
      failure = LunaEvent.chatTimedOut;
    } catch (_) {
      failure = LunaEvent.chatFailed;
    }
    if (_isCurrentReply(turn)) _finishReply(turn, failure);
  }

  void _finishReply(_LunaReplyTurn turn, LunaEvent? failure) {
    final conversationId = turn.conversationId;
    _stopActiveReply(turn);
    final current = _messagesByConversation[conversationId]!;
    final saved = _saveReplyMessages(conversationId, [
      for (final message in current)
        if (message.replyTurnId != turn.id)
          message
        else if (failure == null)
          message.copyWith(completeReply: true, replyGroupId: turn.id)
        else if (message.isUser)
          message.markReplyFailed()
        else
          message,
    ]);
    if (turn.inboxEventId case final id? when failure == null) {
      runLunaDetached(
        _ackInboxAfterSave([id], saved),
        LunaEvent.backgroundFailed,
      );
    }
    if (failure != null || turn.useLiveApi || turn.stagedFromInbox) {
      LunaDiagnostics.record(
        failure ?? LunaEvent.chatReady,
        statusCode: turn.responseStatus,
        latencyMs: turn.responseLatencyMs,
      );
    }
    if (failure == null) _scheduleMaintenance(conversationId);
    if (failure == null &&
        current.any(
          (m) => !m.isUser && !m.replyDeferred && m.replyTurnId == turn.id,
        )) {
      _scheduleFollowup(turn);
    }
    _drainInboxQueue(turn.session);
    _drainReplyQueue(turn.session);
  }
}
