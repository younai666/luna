part of '../luna_chat_engine.dart';

extension _LunaChatDispatch on LunaChatEngine {
  Future<void> _dispatchLiveCompletion({
    required _LunaReplyTurn turn,
    required CharacterCardDto card,
    required ChatTimeContextDto? timeContext,
    required List<LunaChatMessage> allMessages,
  }) async {
    final conversationId = turn.conversationId;
    if (turn.reading case final reading?) await reading;
    if (!_isCurrentReply(turn)) return;
    if (turn.followup == null && turn.readyToTypeMs == null) {
      final previous = DateTime.tryParse(timeContext?.previousMessageAt ?? '');
      final current = DateTime.tryParse(timeContext?.currentMessageAt ?? '');
      final sent = allMessages.where(
        (m) => m.isUser && m.replyTurnId == turn.id,
      );
      await _beginTurnReading(
        turn,
        sentAtMs: LunaChatEngine._epochMs(),
        characters: sent.fold(0, (n, m) => n + m.text.runes.length),
        photos: sent.fold(0, (n, m) => n + m.visualAttachmentCount),
        gap: previous == null || current == null
            ? null
            : current.difference(previous),
      );
    }
    if (!_isCurrentReply(turn)) return;
    final int retainedStart = await _memoryPromptStart(
      conversationId,
      card.id,
      allMessages,
    );
    if (!_isCurrentReply(turn)) return;
    final startIdx = _dispatchStart(allMessages, retainedStart, card.id, turn);
    final List<LunaChatMessage> window = allMessages.sublist(startIdx);
    final String? jobId;
    if (turn.followup == null &&
        chatCompletion == null &&
        LunaBackgroundBridge.isDetachedExecutionAvailable) {
      if (!LunaRustBridge.isLiveProviderReadyFor(card.id)) {
        throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
      }
      jobId =
          'job_${turn.id}_${LunaChatEngine._epochMs()}_${++_detachedAttempt}';
    } else {
      jobId = null;
    }
    try {
      await _dispatchPreparedCompletion(
        turn: turn,
        card: card,
        allMessages: allMessages,
        window: window,
        startIdx: startIdx,
        timeContext: timeContext,
        jobId: jobId,
      );
    } finally {
      if (jobId != null && turn.detachedJobId == null) {
        await LunaBackgroundBridge.discardPreparedDetachedMedia(jobId);
      }
    }
  }

  // Skip history that cannot possibly fit before resolving photos, quotes and
  // sticker labels. Rust computes the final budget per request, including search.
  int _dispatchStart(
    List<LunaChatMessage> messages,
    int retained,
    String cardId,
    _LunaReplyTurn turn,
  ) {
    final anchor = turn.followup == null
        ? messages.indexWhere((m) => m.replyTurnId == turn.id)
        : messages.lastIndexWhere((m) => m.isUser && !m.isRecalled);
    // A recovered detached reply can be the first visible turn. Its delivered
    // assistant bubbles are the anchor; there is no user text to synthesize.
    if (anchor < 0) {
      if (turn.followup != null &&
          messages.isNotEmpty &&
          !messages.last.isUser) {
        return 0;
      }
      throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
    }
    var floor = math.min(retained, anchor);
    while (floor > 0 && messages[floor - 1].isUser && messages[floor].isUser) {
      floor--;
    }
    var left = LunaRustBridge.textModelFor(cardId).value.contextLength;
    int? start;
    for (var i = messages.length - 1; i >= floor; i--) {
      final m = messages[i];
      if (!m.isRecalled && m.text.isNotEmpty) left -= 12 + (m.text.length ~/ 2);
      if (i <= anchor &&
          m.isUser &&
          !m.isRecalled &&
          (i == 0 || !messages[i - 1].isUser)) {
        if (left < 0) return start ?? i;
        start = i;
      }
    }
    return floor;
  }

  Future<void> _dispatchPreparedCompletion({
    required _LunaReplyTurn turn,
    required CharacterCardDto card,
    required List<LunaChatMessage> allMessages,
    required List<LunaChatMessage> window,
    required int startIdx,
    required ChatTimeContextDto? timeContext,
    required String? jobId,
  }) async {
    final conversationId = turn.conversationId;
    final hashes = {
      for (final message in window)
        if (message.sticker
            case LunaStickerAttachment(description: null, :final contentHash)
            when !message.isRecalled && contentHash != null)
          contentHash,
    }.toList(growable: false);
    final semantic = <String, String>{};
    if (hashes.isNotEmpty && LunaRustBridge.hasMemoryStorage) {
      try {
        final descriptions = await stickerDescriptions(sha256: hashes);
        for (final (index, value) in descriptions.indexed) {
          if (value != null) semantic[hashes[index]] = value;
        }
      } catch (_) {
        LunaDiagnostics.record(LunaEvent.storageFailed);
      }
    }
    if (!_isCurrentReply(turn)) return;

    String? description(LunaStickerAttachment sticker) =>
        sticker.description ?? semantic[sticker.contentHash];
    String caption(LunaStickerAttachment sticker) =>
        switch (description(sticker)) {
          final label? => '[表情包: $label]',
          null => '[表情包]',
        };
    String stickerKey(LunaChatMessage message) => 'sticker:${message.id}';
    final stickerInputs = <StickerMediaDto>[];
    for (final message in window.reversed) {
      if (message.sticker?.media case final media?
          when message.isUser &&
              !message.isRecalled &&
              message.replyTurnId == turn.id) {
        stickerInputs.add(media);
      }
    }
    final encodedByMessageId = await encodeVisionWindow(
      [
        for (final message in window.reversed)
          if (message.isUser && !message.isRecalled) ...[
            for (final photo in message.photos) MapEntry(message.id, photo),
            if (message.sticker case final sticker?
                when message.replyTurnId == turn.id &&
                    description(sticker) == null)
              MapEntry(stickerKey(message), sticker.firstFrame),
          ],
      ],
      loadPhoto: jobId == null
          ? _loadEncodedPhoto
          : (photo) => LunaPhotoPicker.encodePhotoForVision(
              photo,
              detachedJobId: jobId,
            ),
      loadSlices: jobId == null
          ? _loadPhotoEncoding
          : (photo, count) => LunaPhotoPicker.encodePhotoSlicesForVision(
              photo,
              count,
              detachedJobId: jobId,
            ),
      isCurrent: () => _isCurrentReply(turn),
    );

    if (!_isCurrentReply(turn)) return;

    final List<ChatTurnInput> turns = <ChatTurnInput>[];
    final quoteSourceIndices =
        window.any((message) => message.replyToMessageId != null)
        ? {
            for (final (index, message) in allMessages.indexed)
              message.id: index,
          }
        : null;
    int previousTextBytes = 0;
    final latestUserMessages = <String>[];
    for (final (windowIndex, msg) in window.indexed) {
      if (msg.isUser && msg.isRecalled) continue;
      final String role = msg.isUser ? 'user' : 'assistant';
      final images = <ChatImageInput>[
        for (final image in encodedByMessageId[msg.id] ?? const [])
          ChatImageInput(
            mimeType: image.mimeType,
            base64Data: image.base64Data,
            filePath: image.filePath,
          ),
        for (final image in encodedByMessageId[stickerKey(msg)] ?? const [])
          ChatImageInput(
            mimeType: image.mimeType,
            base64Data: image.base64Data,
            filePath: image.filePath,
            isSticker: true,
          ),
      ];
      final bool previousTurnIsSameRole =
          turns.isNotEmpty && turns.last.role == role;
      final text = switch (msg) {
        LunaChatMessage(isUser: true) when msg.text.trim().isNotEmpty =>
          msg.text.trim(),
        LunaChatMessage(isUser: true) when msg.hasPhotos && images.isEmpty =>
          '（分享了一张图片）',
        LunaChatMessage(isUser: true) => '',
        LunaChatMessage(recall: final recalled?)
            when LunaRustBridge.hasNativeEngine =>
          assistantRecallHistoryText(raw: recalled.text),
        LunaChatMessage(isRecalled: true) => '',
        LunaChatMessage(:final text) when text.isNotEmpty => text,
        LunaChatMessage(hasPhotos: true) when !previousTurnIsSameRole =>
          '给你发过去啦',
        _ => '',
      };
      final body = [
        if (text.isNotEmpty) text,
        if (msg.sticker case final sticker? when !msg.isRecalled)
          caption(sticker),
      ].join('\n');
      final isAssistantPhoto =
          previousTurnIsSameRole && !msg.isUser && msg.hasPhotos;
      if (body.isEmpty && images.isEmpty && !isAssistantPhoto) continue;
      if (!previousTurnIsSameRole) latestUserMessages.clear();
      if (msg.isUser) latestUserMessages.add(text);
      final previous = previousTurnIsSameRole ? turns.removeLast() : null;
      final String previousText = previous?.content ?? '';
      final String mergedText = previousText.isEmpty
          ? body
          : (body.isEmpty ? previousText : '$previousText\n$body');
      final int mergedTextBytes =
          (previous == null ? 0 : previousTextBytes) +
          (previousText.isNotEmpty && body.isNotEmpty ? 1 : 0) +
          utf8.encode(body).length;
      previousTextBytes = mergedTextBytes;
      final List<ChatImageInput> mergedImages = previous == null
          ? images
          : [...previous.images, ...images];
      final int? sourceIndex = quoteSourceIndices?[msg.replyToMessageId];
      final source = sourceIndex != null && sourceIndex < startIdx + windowIndex
          ? allMessages[sourceIndex]
          : null;
      final quote = !msg.isRecalled && msg.replyToMessageId != null
          ? ReplyQuoteInput(
              afterBytes: mergedTextBytes,
              source: switch (source) {
                null => ReplyQuoteSource.unavailable,
                _ when source.isRecalled => ReplyQuoteSource.recalled,
                _ when source.isUser => ReplyQuoteSource.user,
                _ => ReplyQuoteSource.assistant,
              },
              text: switch (source) {
                null || LunaChatMessage(isRecalled: true) => '',
                LunaChatMessage(:final text, sticker: final sticker?) => [
                  if (text.isNotEmpty) text,
                  caption(sticker),
                ].join('\n'),
                _ => source.text,
              },
              imageCount: source?.isRecalled == false
                  ? source!.visualAttachmentCount
                  : 0,
            )
          : null;
      final hasTextTarget = msg.hasText || msg.hasSticker;
      final target = msg.isUser && (hasTextTarget || images.isNotEmpty)
          ? ReplyTargetInput(
              messageId: msg.id,
              afterBytes: mergedTextBytes,
              photoIndex: hasTextTarget
                  ? null
                  : (previous?.images.length ?? 0) + 1,
            )
          : null;
      final messageTimes = previous?.messageTimes ?? <ChatMessageTimeInput>[];
      messageTimes.add(
        ChatMessageTimeInput(
          afterBytes: mergedTextBytes,
          sentAt: LunaChatEngine._messageTime(msg),
        ),
      );
      turns.add(
        ChatTurnInput(
          role: role,
          content: mergedText,
          images: mergedImages,
          messageTimes: messageTimes,
          replyQuotes: quote == null
              ? previous?.replyQuotes
              : [...?previous?.replyQuotes, quote],
          replyTargets: target == null
              ? previous?.replyTargets
              : [...?previous?.replyTargets, target],
        ),
      );
    }

    final String latestUserTurnText =
        timeContext?.currentUserText ??
        (turns.isNotEmpty && turns.last.role == 'user'
            ? latestUserMessages.join('\n')
            : allMessages.last.text);

    final interactionContext = _replyInteractionContext(
      allMessages,
      turn,
      currentStickers: stickerInputs,
    );
    final interjectedDuring = {
      for (final message in allMessages)
        if (message.replyTurnId == turn.id) ?message.interjectedDuringReplyId,
    };
    final hasCompletedInterjection =
        interjectedDuring.isNotEmpty &&
        window.any(
          (message) =>
              !message.isUser &&
              message.replyTurnId == null &&
              interjectedDuring.contains(message.replyGroupId),
        );
    final bool userAskedForGif =
        turn.followup == null && _looksLikeGifRequest(latestUserTurnText);
    final bool autoGenerateImage = LunaRustBridge.isImageProviderReadyFor(
      card.id,
    );
    if (hasCompletedInterjection) {
      turn.systemPromptOverride = LunaChatEngine._interjectionContext;
    }
    final systemPromptOverride = turn.systemPromptOverride;

    if (jobId != null) {
      final committed = await _persistChatChanges();
      if (!_isCurrentReply(turn)) return;
      if (!committed && LunaChatStorage.isPersistenceAvailable) {
        throw const _LunaReplyFailure(LunaEvent.storageFailed);
      }
      final userMsgId = allMessages
          .lastWhere((m) => m.isUser && m.replyTurnId == turn.id)
          .id;
      turn.requestId = LunaRustBridge.beginRequest();
      final Map<String, Object?> payload = _buildDetachedJobPayload(
        jobId: jobId,
        turn: turn,
        card: card,
        retainedStart: startIdx,
        systemPromptOverride: systemPromptOverride,
        turns: turns,
        interactionContext: interactionContext,
        timeContext: timeContext,
        userMessageId: userMsgId,
        userAskedForGif: userAskedForGif,
        autoGenerateImage: autoGenerateImage,
      );
      turn.detachedJobId = jobId;
      final LunaNativeDetachedJob submitted;
      try {
        final result = await LunaBackgroundBridge.submitDetachedJob(
          payload,
          isCurrent: () => _isCurrentReply(turn) || _disposed,
        );
        if (result == null) {
          LunaRustBridge.cancelRequest(turn.requestId);
          turn.detachedJobId = null;
          if (!_isCurrentReply(turn)) return;
          throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
        }
        submitted = result;
      } catch (_) {
        LunaRustBridge.cancelRequest(turn.requestId);
        turn.detachedJobId = null;
        rethrow;
      }
      if (!_isCurrentReply(turn)) return;
      await _waitForDetachedJob(turn, submitted.jobId);
      if (turn.detachedErrorEvent case final LunaEvent err) {
        throw _LunaReplyFailure(err);
      }
      return;
    }

    final complete = chatCompletion ?? LunaRustBridge.sendLiveChatMessage;
    if (chatCompletion == null) turn.requestId = LunaRustBridge.beginRequest();
    final live = await complete(
      messages: turns,
      conversationId: conversationId,
      retainedStart: startIdx,
      interactionContext: interactionContext,
      cardId: card.id,
      requestId: turn.requestId,
      timeContext: timeContext,
      systemPromptOverride: systemPromptOverride,
    );

    if (!_isCurrentReply(turn)) return;
    turn.deadlineTimer?.cancel();
    turn.deadlineTimer = null;

    if (live == null) {
      throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
    }
    turn.responseStatus = live.statusCode;
    turn.responseLatencyMs = live.latencyMs;
    turn.cachedInputTokens = live.cachedInputTokens;
    turn.totalInputTokens = live.totalInputTokens;
    if (!live.ok) {
      throw _LunaReplyFailure(
        LunaDiagnostics.chatFailureFor(live.statusCode, live.errorMessage),
      );
    }
    turn.sustain = live.followupSustain == true;
    turn.checkinDelivery = live.checkinDelivery;
    turn.rhythm = live.typingRhythm;

    ImageGenDirectiveDto? imageDirective = live.imageGenRequest;
    final sticker = live.sticker == null
        ? null
        : LunaStickerAttachment.fromMedia(live.sticker!);
    if (autoGenerateImage && sticker == null) {
      if (imageDirective != null && userAskedForGif && !imageDirective.isGif) {
        imageDirective = ImageGenDirectiveDto(
          prompt: imageDirective.prompt,
          isGif: true,
          useImg2Img: imageDirective.useImg2Img,
        );
      } else if (imageDirective == null && userAskedForGif) {
        final String cardHint = card.description.trim();
        final String fallbackPrompt =
            'Cute expressive character animation, ${cardHint.isNotEmpty ? '$cardHint, ' : ''}'
            'user request: ${latestUserTurnText.trim()}, warm aesthetic lighting';
        imageDirective = ImageGenDirectiveDto(
          prompt: fallbackPrompt,
          isGif: true,
          useImg2Img: allMessages.last.photos.isNotEmpty,
        );
      }
    }
    final bool hasImageTask =
        imageDirective != null &&
        LunaRustBridge.isImageProviderReadyFor(card.id);
    final hasMedia = hasImageTask || sticker != null;
    final (
      :segments,
      :postImageSegments,
      :imageQuoteId,
      :recall,
    ) = _visibleReply(
      live.segments,
      live.postImageSegments,
      hasImage: hasMedia,
      fallbackText: live.replyText,
      segmentQuotes: live.segmentQuotes,
      legacyQuoteId: live.replyToMessageId,
      singleUserMessageId: interactionContext.singleUserMessageId,
      recallPlan: live.recallDirective,
    );
    if (hasMedia || segments.isNotEmpty) {
      turn.followupDelay = live.followupDelaySec;
    }
    if (live.silentCompletion && segments.isEmpty && !hasMedia) return;

    final reaction = recall == null && turn.followup == null
        ? live.reactionEmoji
        : null;
    Future<bool>? reactionLead;
    if (reaction != null) {
      final remainingMs = turn.readyToTypeMs! - LunaChatEngine._epochMs();
      if (remainingMs > 0 && !await _waitForReplySegment(turn, remainingMs)) {
        return;
      }
      if (segments.isNotEmpty || hasMedia) {
        _previewReplyReaction(turn, reaction);
        reactionLead = _waitForReplySegment(
          turn,
          LunaChatEngine._reactionLeadMs,
        );
      }
    }

    LunaPickedPhoto? photo;
    if (hasImageTask) {
      photo = await _prepareReplyImage(
        turn: turn,
        directive: imageDirective,
        cardId: card.id,
        history: allMessages,
      );
      if (!_isCurrentReply(turn)) return;
      LunaDiagnostics.record(LunaEvent.imageReady);
    }
    _stageReply(
      turn,
      segments,
      recall: recall,
      imageQuoteId: imageQuoteId,
      reactionEmoji: reaction,
      photo: photo,
      sticker: sticker,
      postImageSegments: postImageSegments,
    );
    if (reactionLead != null) await reactionLead;
  }
}

typedef _ReplyBubble = ({String text, String? quoteId});

({
  List<_ReplyBubble> segments,
  List<_ReplyBubble> postImageSegments,
  String? imageQuoteId,
  RecallDirectiveDto? recall,
})
_visibleReply(
  List<String> beforeImage,
  List<String> afterImage, {
  required bool hasImage,
  required List<ReplySegmentQuoteDto>? segmentQuotes,
  required String? legacyQuoteId,
  required RecallDirectiveDto? recallPlan,
  String? singleUserMessageId,
  String fallbackText = '',
}) {
  final pre = beforeImage.isNotEmpty
      ? beforeImage
      : (afterImage.every((text) => text.isEmpty) && fallbackText.isNotEmpty
            ? [fallbackText]
            : const <String>[]);
  final quoteIds = <int?, String>{};
  final textSegmentCount = pre.length + afterImage.length;
  if (segmentQuotes case final quotes?) {
    for (final quote in quotes) {
      final index = quote.segmentIndex;
      if (quote.messageId != singleUserMessageId &&
          (index == null || (index >= 0 && index < textSegmentCount))) {
        quoteIds.putIfAbsent(index, () => quote.messageId);
      }
    }
  } else if (legacyQuoteId case final legacyId?
      when legacyId != singleUserMessageId) {
    final firstText = pre.indexWhere((text) => text.isNotEmpty);
    if (firstText >= 0) {
      quoteIds[firstText] = legacyId;
    } else if (hasImage) {
      quoteIds[null] = legacyId;
    } else {
      final firstPost = afterImage.indexWhere((text) => text.isNotEmpty);
      if (firstPost >= 0) {
        quoteIds[pre.length + firstPost] = legacyId;
      }
    }
  }
  final postImageSegments = [
    for (final (index, text) in afterImage.indexed)
      if (text.isNotEmpty) (text: text, quoteId: quoteIds[pre.length + index]),
  ];
  final segments = [
    for (final (index, text) in pre.indexed)
      if (text.isNotEmpty) (text: text, quoteId: quoteIds[index]),
    if (!hasImage) ...postImageSegments,
  ];
  RecallDirectiveDto? recall;
  if (recallPlan case final plan? when !hasImage) {
    final before = plan.precedingSegments;
    if (plan.draft.isNotEmpty && pre.skip(before).any((s) => s.isNotEmpty)) {
      recall = RecallDirectiveDto(
        draft: plan.draft,
        precedingSegments: pre.take(before).where((s) => s.isNotEmpty).length,
      );
    }
  }
  return (
    segments: segments,
    postImageSegments: hasImage ? postImageSegments : const [],
    imageQuoteId: quoteIds[null],
    recall: recall,
  );
}
