part of '../luna_chat_engine.dart';

class _LunaReplySession {
  _LunaReplySession(this.cardId, this.typing, this.inboxTyping);

  final String cardId;
  final LunaTypingRhythm typing;
  final LunaTypingRhythm inboxTyping;
  final queue = <_LunaReplyTurn>[];
  final inboxQueue = <_LunaReplyTurn>[];
  // Reading a merged send may overlap a native notification, but only one
  // turn may own previews and deliver bubbles for this conversation.
  _LunaReplyTurn? current;
  _LunaReplyTurn? get active => current?.fromInbox == false ? current : null;
  _LunaReplyTurn? get activeInbox =>
      current?.fromInbox == true ? current : null;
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
  int? cachedInputTokens;
  int? totalInputTokens;
  int? sentTurnCount;
  int? sentBubbleCount;
  bool? sentTrimmed;
  bool deliveredAny = false;
  String? detachedJobId;
  String? inboxEventId;
  bool retry = false;
  bool stagedFromInbox = false;
  LunaEvent? detachedErrorEvent;
  String? failureDetail;
}

class _LunaReplyFailure implements Exception {
  const _LunaReplyFailure(this.event, {this.detail});

  final LunaEvent event;
  final String? detail;
}

extension _LunaReplyQueue on LunaChatEngine {
  void _stopActiveReply(_LunaReplyTurn turn) {
    final session = turn.session;
    assert(identical(session.current, turn));
    session.current = null;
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

  static final RegExp _whitespace = RegExp(r'\s+');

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
    for (final message
        in turn.followup == null
            ? history.reversed
            : const <LunaChatMessage>[]) {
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
      // Rust's maximum recall cooldown is 18 user turns. Earlier history
      // cannot change eligibility, even in a conversation with no recalls.
      if ((lastRecall != null || turnsSinceRecall >= 18) && !countReactions) {
        break;
      }
    }
    final recentReactions = <ChatRecentReactionDto>[];
    for (final message in history.reversed.take(10)) {
      if (message.isRecalled || message.replyDeferred || !message.hasReaction) {
        continue;
      }
      final rawText = message.text.trim();
      final excerptSource = rawText.isNotEmpty
          ? rawText
          : (message.hasSticker ? '[表情包]' : (message.hasPhotos ? '[图片]' : ''));
      final normalized = excerptSource.replaceAll(_whitespace, ' ');
      final runes = normalized.runes;
      final excerpt = runes.length > 28
          ? '${String.fromCharCodes(runes.take(28))}…'
          : normalized;
      recentReactions.add(
        ChatRecentReactionDto(
          fromUser: !message.isUser,
          emoji: message.reactionEmoji!.trim(),
          excerpt: excerpt,
        ),
      );
      if (recentReactions.length >= 4) break;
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
      recentReactions: recentReactions.isEmpty
          ? null
          : recentReactions.reversed.toList(growable: false),
    );
  }

  (
    Set<String> replaced,
    _LunaReplyTurn? interrupted,
    LunaChatMessage? retainedBubble,
  )
  _interruptReplyOnSend(
    _LunaReplySession session,
    List<LunaChatMessage> history,
  ) {
    final active = session.current;
    if (active == null) return (const <String>{}, null, null);

    final imminent = active.typing.bubbleImminent;
    final hasLanded =
        active.deliveredAny ||
        history.any(
          (m) => !m.isUser && !m.replyDeferred && m.replyTurnId == active.id,
        );
    if (hasLanded || (active.followup != null && imminent)) {
      if (imminent) {
        active.stopAfterBubble = true;
        final nextBubble = history
            .where((m) => m.replyDeferred && m.replyTurnId == active.id)
            .firstOrNull;
        return (const <String>{}, active, nextBubble);
      }
      _stopActiveReply(active);
      return (const <String>{}, active, null);
    }
    if (active.fromInbox) return (const <String>{}, null, null);

    final replaced = {active.id};
    session.queue.removeWhere((turn) {
      if (turn.stagedFromInbox) return false;
      replaced.add(turn.id);
      return true;
    });
    if (replaced.contains(session.merging?.id)) _clearMergeWindow(session);
    _cancelUnfinishedReply(active);
    return (replaced, null, null);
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
    if (_disposed || !_historyHydrated) return;
    final incoming = session.inboxQueue.isNotEmpty;
    if (session.current != null) {
      if (incoming && session.current!.followup != null) {
        // Finishing the optional continuation re-enters this method.
        _invalidateFollowupView(session.cardId);
      }
      return;
    }
    final queue = incoming ? session.inboxQueue : session.queue;
    if (queue.isEmpty || identical(queue.first, session.merging)) return;
    final turn = session.current = queue.removeAt(0);
    if (incoming) _refreshTopPillForCurrentRole();
    unawaited(_runReply(turn));
  }

  Future<void> _runReply(_LunaReplyTurn turn) async {
    final conversationId = turn.conversationId;
    LunaEvent? failure;
    try {
      final cardId = turn.session.cardId;
      final history = _messagesByConversation[conversationId]!;
      if (!turn.stagedFromInbox) {
        final owner = history.lastIndexWhere(
          (message) => message.isUser && message.replyTurnId == turn.id,
        );
        if (owner < 0 && turn.followup == null) {
          throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
        }
        if (turn.useLiveApi) {
          final card = LunaRustBridge.characterCard(cardId);
          if (card == null) {
            throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
          }
          final throughUser = turn.followup == null
              ? history.take(owner + 1)
              : history;
          final first = owner < 0
              ? -1
              : history.indexWhere(
                  (message) => message.isUser && message.replyTurnId == turn.id,
                );
          final preceding = first <= 0
              ? -1
              : history.lastIndexWhere(
                  (message) =>
                      !message.replyDeferred &&
                      !message.isCallRecord &&
                      !message.isRecalled,
                  first - 1,
                );
          final previous = preceding < 0 ? null : history[preceding];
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
                if (!message.isCallRecord &&
                    (message.replyTurnId == turn.id ||
                        message.replyTurnId == null))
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
      turn.failureDetail = error.detail;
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
    final completed = <LunaChatMessage>[];
    var delivered = turn.deliveredAny;
    for (final message in current) {
      // A native result may already have been acknowledged after staging.
      // Keep its schedule intact for recovery rather than exposing or losing it.
      if (message.replyTurnId != turn.id ||
          (failure != null && turn.stagedFromInbox)) {
        completed.add(message);
      } else if (!message.replyDeferred) {
        // A failed or interrupted turn must never expose an undelivered draft.
        delivered |= !message.isUser;
        completed.add(
          failure != null && message.isUser
              ? message.markReplyFailed()
              : message.copyWith(completeReply: true, replyGroupId: turn.id),
        );
      }
    }
    final saved = _saveReplyMessages(conversationId, completed);
    _recordReplyOutcome(turn, failure, saved);
    if (failure == LunaEvent.chatEmptyReply &&
        turn.followup == null &&
        _foreground &&
        _openCardId == turn.session.cardId &&
        _activeConversationId == conversationId) {
      onToast?.call('模型没有返回正文，点警告图标重试', isError: true);
    }
    if (failure == null && !turn.stopAfterBubble && delivered) {
      _scheduleFollowup(turn);
    }
    _drainReplyQueue(turn.session);
  }

  void _recordReplyOutcome(
    _LunaReplyTurn turn,
    LunaEvent? failure,
    Future<bool> saved,
  ) {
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
        detail: failure == null
            ? LunaDiagnostics.combineDetails([
                LunaDiagnostics.cacheHitSummary(
                  turn.cachedInputTokens,
                  turn.totalInputTokens,
                ),
                LunaDiagnostics.promptSendSummary(
                  turn.sentTurnCount,
                  turn.sentBubbleCount,
                  turn.sentTrimmed,
                ),
              ])
            : turn.failureDetail,
      );
    }
    if (failure == null) _scheduleMaintenance(turn.conversationId);
  }

  void _trimInterruptedReplyNotifications(
    _LunaReplyTurn turn,
    LunaChatMessage? retainedBubble,
    Future<bool> saved,
  ) {
    if (turn.detachedJobId case final job?) {
      runLunaDetached(
        saved.then((committed) async {
          if (committed) await LunaBackgroundBridge.cancelDetachedJob(job);
        }),
        LunaEvent.backgroundFailed,
      );
      return;
    }
    if (turn.inboxEventId case final event?) {
      runLunaDetached(
        LunaBackgroundBridge.trimRoleNotificationDelivery(
          event,
          keepThroughMs:
              retainedBubble?.deliveryTiming?.deliverAtMs.toInt() ?? 0,
        ),
        LunaEvent.backgroundFailed,
      );
      if (retainedBubble != null) {
        // The shortened schedule is already in chat history after this write.
        // Consuming the old inbox copy prevents worker recovery replaying it.
        runLunaDetached(
          _ackInboxAfterSave([event], saved).then((acked) {
            if (acked) turn.inboxEventId = null;
          }),
          LunaEvent.backgroundFailed,
        );
      }
    }
  }
}
