part of '../luna_chat_engine.dart';

extension _LunaReplyDelivery on LunaChatEngine {
  bool _isCurrentReply(_LunaReplyTurn turn) =>
      !_disposed && identical(turn.session.current, turn);

  Future<bool> _waitForReplySegment(_LunaReplyTurn turn, int ms) async {
    final pending = turn.segmentWait = Completer<void>();
    turn.segmentTimer = Timer(Duration(milliseconds: ms), () {
      turn.segmentWait = null;
      pending.complete();
    });
    await pending.future;
    turn.segmentWait = null;
    turn.segmentTimer = null;
    return _isCurrentReply(turn);
  }

  void _previewReplyReaction(_LunaReplyTurn turn, String emoji) {
    final messages = _messagesByConversation[turn.conversationId];
    if (messages == null) return;
    final ownerIndex = messages.lastIndexWhere(
      (message) =>
          message.isUser &&
          (message.replyTurnId == turn.id || message.replyGroupId == turn.id),
    );
    if (ownerIndex < 0) return;
    turn.session.reactionPreview = (
      messageId: messages[ownerIndex].id,
      emoji: emoji,
    );
    _emit();
  }

  Future<void> _beginTurnReading(
    _LunaReplyTurn turn, {
    required int sentAtMs,
    required int characters,
    required int photos,
    required Duration? gap,
  }) async {
    final revision = ++turn.readingRevision;
    final native = LunaRustBridge.hasNativeEngine && chatCompletion == null;
    ReplyAttention? stateAttention;
    if (native && LunaRustBridge.hasMemoryStorage) {
      try {
        final now = clock.now();
        final live = await rust_proactive.loadLiveCharacterState(
          cardId: turn.session.cardId,
          nowMs: now.millisecondsSinceEpoch,
          localOffsetMinutes: now.timeZoneOffset.inMinutes,
        );
        stateAttention = live?.attention;
      } catch (error) {
        LunaDiagnostics.record(LunaEvent.memoryReadFailed, detail: '读取角色实时状态');
      }
      if (_disposed ||
          revision != turn.readingRevision ||
          !(_isCurrentReply(turn) || turn.session.queue.contains(turn))) {
        return;
      }
    }
    final attention = turn.attention = LunaLocalCadence.attention(
      gap,
      stateAttention,
    );
    final readingMs = native
        ? replyReadingMs(
            attention: attention,
            characters: characters,
            photos: photos,
          ).toInt()
        : LunaLocalCadence.readingMs(attention, characters, photos);
    final ready = turn.readyToTypeMs = sentAtMs + readingMs;
    turn.session.typing.beginReading(ready);
  }

  List<ReplyDeliveryTiming> _planDelivery(
    _LunaReplyTurn turn,
    List<LunaChatMessage> staged,
  ) {
    final bubbles = [
      for (final message in staged)
        ReplyDeliveryBubble(
          text: message.recall?.text ?? message.text,
          recalled: message.isRecalled,
        ),
    ];
    final now = LunaChatEngine._epochMs();
    final ready = turn.readyToTypeMs ?? now;
    final notBefore = turn.earliestBubbleMs ?? 0;
    final useCredit = turn.followup == null;
    return LunaRustBridge.hasNativeEngine && chatCompletion == null
        ? planReplyDelivery(
            bubbles: bubbles,
            attention: turn.attention,
            rhythm: turn.rhythm,
            readyToTypeMs: ready,
            resultReadyMs: now,
            notBeforeMs: notBefore,
            creditRequestTime: useCredit,
          )
        : LunaLocalCadence.plan(
            bubbles: bubbles,
            attention: turn.attention,
            rhythm: turn.rhythm,
            readyToTypeMs: ready,
            resultReadyMs: now,
            notBeforeMs: notBefore,
            creditRequestTime: useCredit,
          );
  }

  void _stageReply(
    _LunaReplyTurn turn,
    List<({String text, String? quoteId})> segments, {
    RecallDirectiveDto? recall,
    String? voicePath,
    List<String>? snapshotIds,
    String? imageQuoteId,
    String? reactionEmoji,
    LunaPickedPhoto? photo,
    LunaStickerAttachment? sticker,
    List<({String text, String? quoteId})> postImageSegments = const [],
  }) {
    LunaChatMessage stage({
      String? voice,
      List<String>? snapshot,
      String text = '',
      LunaPickedPhoto? photo,
      LunaStickerAttachment? sticker,
      String? replyTo,
      ({String text, int atMs})? recall,
    }) => LunaChatMessage(
      id: 'msg_${++_messageSeq}',
      sender: LunaMessageSender.ai,
      text: text,
      voicePath: voice,
      snapshotIds: snapshot,
      photos: photo == null ? const [] : [photo],
      sticker: sticker,
      replyToMessageId: replyTo,
      recall: recall,
      replyGroupId: turn.id,
      replyTurnId: turn.id,
      replyDeferred: true,
    );

    String? validQuote(String? id) =>
        _validAiReplySource(turn.conversationId, id);
    final staged = <LunaChatMessage>[
      for (final (index, segment) in segments.indexed) ...[
        if (recall != null && index == recall.precedingSegments)
          stage(recall: (text: recall.draft, atMs: 0)),
        stage(
          text: segment.text,
          voice: index == 0 ? voicePath : null,
          snapshot: index == segments.length - 1 ? snapshotIds : null,
          replyTo: validQuote(segment.quoteId),
        ),
      ],
      if (photo != null) stage(photo: photo, replyTo: validQuote(imageQuoteId)),
      if (sticker != null)
        stage(sticker: sticker, replyTo: validQuote(imageQuoteId)),
      for (final segment in postImageSegments)
        stage(text: segment.text, replyTo: validQuote(segment.quoteId)),
    ];
    final reaction = reactionEmoji?.trim() ?? '';
    if (staged.isEmpty && reaction.isEmpty) {
      throw const _LunaReplyFailure(LunaEvent.chatInvalidResponse);
    }
    final timing = _planDelivery(turn, staged);
    for (final (i, schedule) in timing.indexed) {
      staged[i] = staged[i].copyWith(deliveryTiming: schedule);
    }
    if (turn.followup != null) {
      turn.pendingBubbles = staged;
      return;
    }
    final current = [..._messagesByConversation[turn.conversationId]!];
    final owner = current.lastIndexWhere(
      (message) => message.isUser && message.replyTurnId == turn.id,
    );
    if (reaction.isNotEmpty) {
      if (staged.isEmpty) {
        current[owner] = current[owner].copyWith(reactionEmoji: reaction);
      } else {
        staged[0] = staged[0].copyWith(reactionEmoji: reaction);
      }
    }
    current.insertAll(owner + 1, staged);
    _saveReplyMessages(turn.conversationId, current);
  }

  Future<bool> _saveReplyMessages(
    String conversationId,
    List<LunaChatMessage> messages,
  ) {
    _stageChatMessages(conversationId, messages);
    final cardId = _activeCardId;
    if (cardId != null && conversationId == _activeConversationId) {
      final scope = composerScopeForCard(cardId);
      final draft = _composerDrafts[scope];
      if (draft?.quoteId != null &&
          quoteSourceFor(cardId, draft?.quoteId) == null) {
        _composerDrafts.update(
          scope,
          text: draft!.text,
          quoteId: null,
          photos: draft.photos,
        );
      }
    }
    _emit();
    return _persistChatChanges();
  }

  Future<void> _deliverReplySegments(_LunaReplyTurn turn) async {
    final conversationId = turn.conversationId;
    final session = turn.session;
    final staged = turn.followup != null
        ? turn.pendingBubbles
        : _messagesByConversation[conversationId]!
              .where(
                (message) =>
                    message.replyTurnId == turn.id && message.replyDeferred,
              )
              .toList(growable: false);
    for (var i = 0; i < staged.length; i++) {
      final message = staged[i];
      final timing = message.deliveryTiming!;
      if (message.reactionEmoji case final emoji?
          when session.reactionPreview == null &&
              timing.deliverAtMs.toInt() > LunaChatEngine._epochMs()) {
        _previewReplyReaction(turn, emoji);
      }
      await turn.typing.waitForDelivery(timing);
      if (!_isCurrentReply(turn)) return;
      final sentAtMs = timing.deliverAtMs.toInt();
      final offset =
          message.sentAtOffsetMinutes ??
          DateTime.fromMillisecondsSinceEpoch(sentAtMs)
              .timeZoneOffset
              .inMinutes;
      final current = [..._messagesByConversation[conversationId]!];
      int index;
      if (turn.followup != null) {
        index = current.indexWhere(
          (m) => m.interjectedDuringReplyId == turn.id,
        );
        if (index < 0) index = current.length;
        current.insert(index, message);
      } else {
        index = current.lastIndexWhere((entry) => entry.id == message.id);
        if (index < 0) throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
      }
      if (message.reactionEmoji case final reaction?) {
        final owner = current.lastIndexWhere(
          (entry) =>
              entry.isUser &&
              (entry.replyTurnId == turn.id || entry.replyGroupId == turn.id),
        );
        if (owner >= 0) {
          current[owner] = current[owner].copyWith(reactionEmoji: reaction);
        }
        session.reactionPreview = null;
      }
      final draft = message.recall;
      final recallUntil = timing.recallUntilMs?.toInt() ?? sentAtMs;
      final delivered = message.copyWith(
        sentAtMs: sentAtMs,
        sentAtOffsetMinutes: offset,
        localDate: _LunaBackgroundSync._localDateFromMs(sentAtMs, offset),
        replyDeferred: false,
        clearReaction: true,
        recall: draft == null ? null : (text: draft.text, atMs: recallUntil),
      );
      if (!_foreground || _openCardId != session.cardId) {
        _setUnread(conversationId, true);
      }
      if (draft != null && recallUntil > LunaChatEngine._epochMs()) {
        session.recallPreview = LunaChatMessage(
          id: message.id,
          sender: LunaMessageSender.ai,
          text: draft.text,
          sentAtMs: sentAtMs,
          replyGroupId: message.replyGroupId,
        );
      }
      current[index] = delivered;
      turn.deliveredAny = true;
      final isFinalBubble = i == staged.length - 1 || turn.stopAfterBubble;
      if (isFinalBubble) {
        for (var j = 0; j < current.length; j++) {
          final entry = current[j];
          if (entry.replyTurnId == turn.id && !entry.replyDeferred) {
            current[j] = entry.copyWith(
              completeReply: true,
              replyGroupId: turn.id,
            );
          }
        }
      }
      final last = _lastDeliveredByConversation[conversationId];
      if (last == null || last.atMs <= sentAtMs) {
        _lastDeliveredByConversation[conversationId] = (
          message: isFinalBubble ? current[index] : delivered,
          atMs: sentAtMs,
        );
      }
      final saved = _saveReplyMessages(conversationId, current);
      if (delivered.sticker?.stickerId case final id?
          when !turn.stagedFromInbox && LunaRustBridge.hasMemoryStorage) {
        runLunaDetached(
          saved.then((committed) async {
            if (committed) {
              await recordStickerDelivery(
                cardId: session.cardId,
                stickerId: id,
                sentAtMs: PlatformInt64Util.from(sentAtMs),
              );
            }
          }),
          LunaEvent.storageFailed,
        );
      }
      if (turn.checkinDelivery == delivered.text) {
        runLunaDetached(
          saved.then((committed) async {
            if (committed) {
              await rust_proactive.confirmEventCheckin(
                cardId: session.cardId,
                text: delivered.text,
                sentAtMs: sentAtMs,
              );
            }
          }),
          LunaEvent.memoryWriteFailed,
        );
        turn.checkinDelivery = null;
      }
      if (turn.stopAfterBubble) return;
      if (session.recallPreview != null) {
        final holdMs = recallUntil - LunaChatEngine._epochMs();
        if (holdMs > 0 && !await _waitForReplySegment(turn, holdMs)) return;
        session.recallPreview = null;
        _emit();
      }
    }
  }
}
