part of '../luna_chat_engine.dart';

extension _LunaUserSend on LunaChatEngine {
  bool _sendUserMessage({
    required String cardId,
    String? draftScope,
    String text = '',
    List<LunaPickedPhoto> photos = const [],
    String? quoteId,
    LunaStickerAttachment? sticker,
    String? reservedConversationId,
    String? voicePath,
  }) {
    if (!isRoleHistoryReady(cardId)) return false;
    final String trimmedText = text.trim();
    if (trimmedText.isEmpty && photos.isEmpty && sticker == null) return false;

    final card = LunaRustBridge.characterCard(cardId);
    if (card == null) {
      onToast?.call('该角色卡已删除', isError: true);
      return false;
    }

    final useLiveApi =
        chatCompletion != null ||
        LunaRustBridge.textModelFor(card.id).value.primaryModel
            .trim()
            .isNotEmpty;

    final String singleLine = trimmedText.replaceAll('\n', ' ').trim();
    final String titleSource = singleLine.isNotEmpty
        ? singleLine
        : (sticker == null ? '图片对话' : '表情包');
    final titleRunes = titleSource.runes.take(27).toList(growable: false);
    final String summaryTitle = titleRunes.length > 26
        ? '${String.fromCharCodes(titleRunes.take(26))}…'
        : titleSource;

    final existingConv = conversationForCard(card.id);
    final String targetConversationId =
        existingConv?.id ??
        reservedConversationId ??
        'chat_${++_conversationSeq}';
    final String userMessageId = 'msg_${++_messageSeq}';
    final validQuoteId = quoteSourceFor(card.id, quoteId)?.id;
    final current =
        _messagesByConversation[targetConversationId] ??
        const <LunaChatMessage>[];
    final session = _replySession(cardId);
    final (replaced, interrupted, retainedBubble) = _interruptReplyOnSend(
      session,
      current,
    );
    final completedInterruption =
        interrupted != null && !_isCurrentReply(interrupted);
    final merging = session.merging;
    final turn =
        replaced.isEmpty &&
            merging != null &&
            merging.conversationId == targetConversationId &&
            merging.useLiveApi == useLiveApi
        ? merging
        : _LunaReplyTurn(
            session,
            targetConversationId,
            userMessageId,
            useLiveApi: useLiveApi,
          );

    _endFollowupChain();
    _followupAnchor = turn.id;
    _followupStarted = null;
    _followupSustain = false;
    _followupRounds = 0;
    final sentAt = clock.now();
    turn.userSentAtMs = sentAt.millisecondsSinceEpoch;
    final LunaChatMessage userMessage = LunaChatMessage(
      id: userMessageId,
      sender: LunaMessageSender.user,
      text: trimmedText,
      voicePath: voicePath,
      photos: photos,
      sticker: sticker,
      sentAtMs: sentAt.millisecondsSinceEpoch,
      sentAtOffsetMinutes: sentAt.timeZoneOffset.inMinutes,
      localDate: sentAt.toIso8601String().substring(0, 10),
      replyToMessageId: validQuoteId,
      interjectedDuringReplyId: interrupted?.id,
      replyTurnId: turn.id,
      replyState: LunaReplyState.pending,
    );

    final sentRevision = draftScope == null
        ? null
        : _composerDrafts.markSent(draftScope);
    _activeCardId = card.id;
    _conversationEntryMessageId = userMessageId;
    if (existingConv == null) {
      _activeConversationId = targetConversationId;
      _conversations.insert(
        0,
        LunaConversationSummary(
          id: targetConversationId,
          title: summaryTitle,
          characterCardId: card.id,
        ),
      );
    } else {
      _activeConversationId = existingConv.id;
      if (existingConv.characterCardId != card.id) {
        final idx = _conversations.indexOf(existingConv);
        _conversations[idx] = existingConv.copyWith(characterCardId: card.id);
      }
    }

    // Commit the shortened schedule with the send so recovery can only
    // resume the retained bubble.
    _stageChatMessages(targetConversationId, [
      if (existingConv == null) ?_opening(cardId),
      for (final previous in current)
        if (interrupted != null && previous.replyTurnId == interrupted.id) ...[
          if (!previous.replyDeferred || previous.id == retainedBubble?.id)
            completedInterruption
                ? previous.copyWith(
                    completeReply: true,
                    replyGroupId: interrupted.id,
                  )
                : previous,
        ] else if (!replaced.contains(previous.replyTurnId))
          previous
        else if (!previous.isUser && !previous.replyDeferred)
          previous.copyWith(completeReply: true)
        else if (previous.isUser)
          previous.copyWith(
            replyTurnId: turn.id,
            replyState: LunaReplyState.pending,
            clearReaction: true,
          ),
      userMessage,
    ]);
    if (LunaRustBridge.hasMemoryStorage) {
      runLunaDetached(
        _recordUserActivityAndSyncSchedule(
          card.id,
          targetConversationId,
          sentAt,
        ),
        LunaEvent.backgroundFailed,
      );
    }
    _emit();

    final saved = _persistChatChanges();
    if (interrupted != null) {
      if (current.any(
        (m) =>
            m.replyTurnId == interrupted.id &&
            m.replyDeferred &&
            m.id != retainedBubble?.id,
      )) {
        _trimInterruptedReplyNotifications(interrupted, retainedBubble, saved);
      }
      if (completedInterruption) {
        _recordReplyOutcome(interrupted, null, saved);
      }
    }
    unawaited(_composerDrafts.flush());
    if (sentRevision != null) {
      runLunaDetached(
        saved.then((committed) async {
          if (committed) {
            await _composerDrafts.confirmSent(draftScope!, sentRevision);
          }
        }),
        LunaEvent.storageFailed,
      );
    }

    if (session.active == null &&
        (session.queue.isEmpty || identical(session.queue.first, turn))) {
      int? previous;
      var characters = trimmedText.runes.length;
      var photoCount = userMessage.visualAttachmentCount;
      for (final message in current.reversed) {
        if (message.replyDeferred) continue;
        if (message.replyTurnId != turn.id &&
            !replaced.contains(message.replyTurnId)) {
          previous = message.sentAtMs;
          break;
        }
        if (message.isUser) {
          characters += message.text.runes.length;
          photoCount += message.visualAttachmentCount;
        }
      }
      turn.reading = _beginTurnReading(
        turn,
        sentAtMs: sentAt.millisecondsSinceEpoch,
        characters: characters,
        photos: photoCount,
        gap: previous == null
            ? null
            : Duration(milliseconds: sentAt.millisecondsSinceEpoch - previous),
      );
    }
    _enqueueReply(turn, mergeSends: true, replacesActive: replaced.isNotEmpty);
    return true;
  }
}
