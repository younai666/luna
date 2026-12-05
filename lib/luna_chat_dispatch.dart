part of 'main.dart';

extension _LunaChatDispatch on LunaChatEngine {
  Future<void> _dispatchLiveCompletion({
    required _LunaReplyTurn turn,
    required int gen,
    required CharacterCardDto card,
    required int? requestId,
    required ChatTimeContextDto? timeContext,
    required List<LunaChatMessage> allMessages,
  }) async {
    final conversationId = turn.conversationId;
    if (turn.readingStarted) {
      _typingRhythm.providerStarted();
    } else {
      final previous = DateTime.tryParse(timeContext?.previousMessageAt ?? '');
      final current = DateTime.tryParse(timeContext?.currentMessageAt ?? '');
      _typingRhythm.begin(
        attention: turn.followup == null
            ? _attentionFor(
                card.id,
                previous == null || current == null
                    ? null
                    : current.difference(previous),
              )
            : null,
        readCharacters: allMessages.last.text.runes.length,
        immediately: turn.followup != null,
      );
    }
    final int retainedStart = await _memoryPromptStart(
      conversationId,
      card.id,
      allMessages,
    );
    if (!_isCurrentReply(conversationId, gen)) return;
    final startIdx = math.min(
      retainedStart,
      turn.followup == null
          ? allMessages.indexWhere((message) => message.replyTurnId == turn.id)
          : allMessages.length - 1,
    );
    final List<LunaChatMessage> window = allMessages.sublist(startIdx);

    final encodedByMessageId = await encodeVisionWindow(
      window.reversed
          .where((message) => message.isUser && !message.isRecalled)
          .expand(
            (message) =>
                message.photos.map((photo) => MapEntry(message.id, photo)),
          ),
      loadPhoto: _loadEncodedPhoto,
      loadSlices: _loadPhotoEncoding,
      isCurrent: () => !_disposed && gen == _replyGen,
    );

    if (!_isCurrentReply(conversationId, gen)) return;

    final List<ChatTurnInput> turns = <ChatTurnInput>[];
    final quoteSourceIndices =
        window.any((message) => message.replyToMessageId != null)
        ? {
            for (final (index, message) in allMessages.indexed)
              message.id: index,
          }
        : null;
    int previousTextBytes = 0;
    for (final (windowIndex, msg) in window.indexed) {
      if (msg.isUser && msg.isRecalled) continue;
      final String role = msg.isUser ? 'user' : 'assistant';
      final images = <ChatImageInput>[
        for (final image in encodedByMessageId[msg.id] ?? const [])
          ChatImageInput(
            mimeType: image.mimeType,
            base64Data: image.base64Data,
          ),
      ];
      final bool previousTurnIsSameRole =
          turns.isNotEmpty && turns.last.role == role;
      final String body = LunaDirectiveSanitizer.buildHistoryTurnBody(
        isUser: msg.isUser,
        rawText: msg.text,
        recalledText: msg.recall?.text,
        hasPhotos: msg.photos.isNotEmpty,
        hasEncodedImages: images.isNotEmpty,
        previousTurnIsSameRole: previousTurnIsSameRole,
      );
      final isAssistantPhoto =
          previousTurnIsSameRole && !msg.isUser && msg.hasPhotos;
      if (body.isEmpty && images.isEmpty && !isAssistantPhoto) continue;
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
              text: source?.isRecalled == false ? source!.text : '',
              imageCount: source?.isRecalled == false
                  ? source!.photos.length
                  : 0,
            )
          : null;
      final target = msg.isUser && (msg.hasText || images.isNotEmpty)
          ? ReplyTargetInput(
              messageId: msg.id,
              afterBytes: mergedTextBytes,
              photoIndex: msg.hasText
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
        turns.isNotEmpty && turns.last.role == 'user'
        ? turns.last.content
        : allMessages.last.text;

    final interactionContext = _replyInteractionContext(allMessages, turn);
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

    if (chatCompletion == null &&
        LunaBackgroundBridge.isDetachedExecutionAvailable) {
      if (!LunaRustBridge.isLiveProviderReadyFor(card.id)) {
        throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
      }
      if (turn.followup == null) {
        unawaited(_recordUserActivityAndSyncSchedule(card.id, conversationId));
      }
      final String userMsgId = turn.followup != null
          ? allMessages.lastWhere((m) => m.isUser).id
          : allMessages
                .lastWhere((m) => m.isUser && m.replyTurnId == turn.id)
                .id;
      final String jobId = 'job_${turn.id}';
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
      final LunaNativeDetachedJob? submitted =
          await LunaBackgroundBridge.submitDetachedJob(payload);
      if (!_isCurrentReply(conversationId, gen)) return;
      if (submitted != null) {
        turn.detachedJobId = submitted.jobId;
        await _waitForDetachedJob(turn: turn, jobId: submitted.jobId, gen: gen);
        if (turn.detachedErrorEvent case final LunaEvent err) {
          throw _LunaReplyFailure(err);
        }
        return;
      }
      turn.detachedJobId = null;
      if (turn.followup != null &&
          (!_foreground || _openCardId != card.id || _followupAnchor == null)) {
        return;
      }
    }

    final complete = chatCompletion ?? LunaRustBridge.sendLiveChatMessage;
    final live = await complete(
      messages: turns,
      conversationId: conversationId,
      retainedStart: startIdx,
      interactionContext: interactionContext,
      cardId: card.id,
      requestId: requestId,
      timeContext: timeContext,
      systemPromptOverride: systemPromptOverride,
    );

    if (!_isCurrentReply(conversationId, gen)) return;

    if (live == null) {
      throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
    }
    turn.responseStatus = live.statusCode;
    turn.responseLatencyMs = live.latencyMs;
    if (!live.ok) {
      throw _LunaReplyFailure(
        LunaDiagnostics.chatFailureFor(live.statusCode, live.errorMessage),
      );
    }
    turn.sustain = live.followupSustain == true;
    turn.checkinDelivery = live.checkinDelivery;
    _typingRhythm.apply(live.typingRhythm);

    ImageGenDirectiveDto? imageDirective = live.imageGenRequest;
    if (autoGenerateImage) {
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
    final (:segments, :postImageSegments, :imageQuoteId, :recall) = _visibleReply(
      live.segments,
      live.postImageSegments,
      hasImage: hasImageTask,
      fallbackText: live.replyText,
      segmentQuotes: live.segmentQuotes,
      legacyQuoteId: live.replyToMessageId,
      singleUserMessageId: interactionContext.singleUserMessageId,
      recallPlan: live.recallDirective,
    );
    if (hasImageTask || segments.isNotEmpty) {
      turn.followupDelay = live.followupDelaySec;
    }
    if (live.silentCompletion && segments.isEmpty && !hasImageTask) return;

    final reaction = recall == null ? live.reactionEmoji : null;
    Future<bool>? reactionLead;
    if (reaction != null) {
      final readingMs = 500 + _interactionRandom.nextInt(601);
      final remainingMs = readingMs - live.latencyMs;
      if (remainingMs > 0 &&
          !await _waitForReplySegment(conversationId, gen, remainingMs)) {
        return;
      }
      if (segments.isNotEmpty || hasImageTask) {
        _previewReplyReaction(turn, reaction);
        reactionLead = _waitForReplySegment(
          conversationId,
          gen,
          LunaChatEngine._reactionLeadMs,
        );
      }
    }

    LunaPickedPhoto? photo;
    if (hasImageTask) {
      photo = await _prepareReplyImage(
        conversationId: conversationId,
        gen: gen,
        directive: imageDirective,
        cardId: card.id,
        history: allMessages,
      );
      if (!_isCurrentReply(conversationId, gen)) return;
      LunaDiagnostics.record(LunaEvent.imageReady);
    }
    _stageReply(
      turn,
      segments,
      recall: recall,
      imageQuoteId: imageQuoteId,
      reactionEmoji: reaction,
      photo: photo,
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
}) _visibleReply(
  List<String> beforeImage,
  List<String> afterImage, {
  required bool hasImage,
  required List<ReplySegmentQuoteDto>? segmentQuotes,
  required String? legacyQuoteId,
  required RecallDirectiveDto? recallPlan,
  String? singleUserMessageId,
  String fallbackText = '',
}) {
  final cleanedPostImage = afterImage
      .map(LunaDirectiveSanitizer.sanitizeAssistantVisibleText)
      .toList(growable: false);
  final rawSegments = beforeImage.isNotEmpty
      ? beforeImage
      : (cleanedPostImage.every((text) => text.isEmpty) &&
                fallbackText.trim().isNotEmpty
            ? [fallbackText]
            : const <String>[]);
  final cleanedSegments = rawSegments
      .map(LunaDirectiveSanitizer.sanitizeAssistantVisibleText)
      .toList(growable: false);
  final quoteIds = <int?, String>{};
  final textSegmentCount = cleanedSegments.length + cleanedPostImage.length;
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
    final firstText = cleanedSegments.indexWhere((text) => text.isNotEmpty);
    if (firstText >= 0) {
      quoteIds[firstText] = legacyId;
    } else if (hasImage) {
      quoteIds[null] = legacyId;
    } else {
      final firstPost = cleanedPostImage.indexWhere(
        (text) => text.isNotEmpty,
      );
      if (firstPost >= 0) {
        quoteIds[cleanedSegments.length + firstPost] = legacyId;
      }
    }
  }
  final postImageSegments = [
    for (final (index, text) in cleanedPostImage.indexed)
      if (text.isNotEmpty)
        (text: text, quoteId: quoteIds[cleanedSegments.length + index]),
  ];
  final segments = [
    for (final (index, text) in cleanedSegments.indexed)
      if (text.isNotEmpty) (text: text, quoteId: quoteIds[index]),
    if (!hasImage) ...postImageSegments,
  ];
  RecallDirectiveDto? recall;
  if (recallPlan case final plan? when !hasImage) {
    final draft = LunaDirectiveSanitizer.sanitizeAssistantVisibleText(
      plan.draft,
    );
    final before = plan.precedingSegments;
    if (draft.isNotEmpty &&
        before < cleanedSegments.length &&
        cleanedSegments.skip(before).any((s) => s.isNotEmpty)) {
      recall = RecallDirectiveDto(
        draft: draft,
        precedingSegments: cleanedSegments
            .take(before)
            .where((s) => s.isNotEmpty)
            .length,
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
