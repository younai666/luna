part of '../luna_chat_engine.dart';

extension _LunaChatDispatch on LunaChatEngine {
  Future<void> _dispatchLiveCompletion({
    required _LunaReplyTurn turn,
    required CharacterCardDto card,
    required ChatTimeContextDto? timeContext,
    required List<LunaChatMessage> allMessages,
  }) async {
    final conversationId = turn.conversationId;
    // Capture the matching prefix before reading delays or UI pagination.
    final prefix = _prefixes[conversationId];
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
    final prompt = await _preparePromptWindow(turn, card.id, allMessages, prefix);
    if (prompt == null || !_isCurrentReply(turn)) return;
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
        prompt: prompt,
        timeContext: timeContext,
        jobId: jobId,
      );
    } finally {
      if (jobId != null && turn.detachedJobId == null) {
        await LunaBackgroundBridge.discardPreparedDetachedMedia(jobId);
      }
    }
  }

  Future<void> _dispatchPreparedCompletion({
    required _LunaReplyTurn turn,
    required CharacterCardDto card,
    required _LunaPromptWindow prompt,
    required ChatTimeContextDto? timeContext,
    required String? jobId,
  }) async {
    final conversationId = turn.conversationId;
    final (:allMessages, :window, :startIdx, :absoluteStart, :prefix) = prompt;
    final hashes = {
      for (final message in window)
        if (message.sticker
            case LunaStickerAttachment(description: null, :final contentHash)
            when !message.isRecalled && contentHash != null)
          contentHash,
    }.toList(growable: false);
    final semantic = <String, String>{};
    final Future<List<String?>?>? descFuture =
        hashes.isNotEmpty && LunaRustBridge.hasMemoryStorage
        ? stickerDescriptions(sha256: hashes).then<List<String?>?>(
            (value) => value,
            onError: (_) {
              LunaDiagnostics.record(LunaEvent.storageFailed);
              return null;
            },
          )
        : null;
    final photoEntries = [
      for (final message in window.reversed)
        if (message.isUser && !message.isRecalled)
          for (final photo in message.photos) MapEntry(message.id, photo),
    ];
    final loadPhoto = jobId == null
        ? _loadEncodedPhoto
        : (LunaPickedPhoto photo) => LunaPhotoPicker.encodePhotoForVision(
            photo,
            detachedJobId: jobId,
          );
    final loadSlices = jobId == null
        ? _loadPhotoEncoding
        : (LunaPickedPhoto photo, int count) =>
              LunaPhotoPicker.encodePhotoSlicesForVision(
                photo,
                count,
                detachedJobId: jobId,
              );
    // Overlap sticker description SQLite lookup with independent photo encoding.
    final photoFuture = photoEntries.isEmpty
        ? Future.value(<String, List<LunaEncodedPhoto>>{})
        : encodeVisionWindow(
            photoEntries,
            loadPhoto: loadPhoto,
            loadSlices: loadSlices,
            isCurrent: () => _isCurrentReply(turn),
          );
    final descriptions = descFuture == null ? null : await descFuture;
    if (descriptions != null) {
      for (final (index, value) in descriptions.indexed) {
        if (value != null) semantic[hashes[index]] = value;
      }
    }
    final encodedPhotos = await photoFuture;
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
    final stickerEntries = [
      for (final message in window.reversed)
        if (message.isUser && !message.isRecalled)
          if (message.sticker case final sticker?
              when message.replyTurnId == turn.id &&
                  description(sticker) == null)
            MapEntry(stickerKey(message), sticker.firstFrame),
    ];
    final usedPhotoBytes = encodedPhotos.values
        .expand((list) => list)
        .fold<int>(0, (sum, item) => sum + item.encodedLength);
    final remainingImageBudget = math.max(
      0,
      16 * 1024 * 1024 - usedPhotoBytes,
    );
    final encodedStickers =
        stickerEntries.isEmpty || remainingImageBudget == 0
        ? const <String, List<LunaEncodedPhoto>>{}
        : await encodeVisionWindow(
            stickerEntries,
            loadPhoto: loadPhoto,
            loadSlices: loadSlices,
            isCurrent: () => _isCurrentReply(turn),
            maxEncodedBytes: remainingImageBudget,
          );
    final encodedByMessageId = encodedStickers.isEmpty
        ? encodedPhotos
        : {...encodedPhotos, ...encodedStickers};

    if (!_isCurrentReply(turn)) return;

    final List<ChatTurnInput> turns = <ChatTurnInput>[];
    final quoteSourceIndices = _quoteSourceIndices(prompt);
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
        LunaChatMessage(isSystemEvent: true) => '（初遇时：${msg.text}）',
        LunaChatMessage(isUser: true) when msg.text.trim().isNotEmpty =>
          msg.text.trim(),
        LunaChatMessage(isUser: true) when msg.hasPhotos && images.isEmpty =>
          '（分享了一张图片）',
        LunaChatMessage(isUser: true) => '',
        LunaChatMessage(recall: final recalled?)
            when LunaRustBridge.hasNativeEngine =>
          _memoizedRecallHistoryText(recalled.text),
        LunaChatMessage(isRecalled: true) => '',
        LunaChatMessage(:final text) when text.isNotEmpty => text,
        LunaChatMessage(hasPhotos: true) => '（发出了一张图片）',
        _ => '',
      };
      final previous = previousTurnIsSameRole ? turns.last : null;
      const int maxImagesPerTurn = 6;
      final int existingImageCount = previous?.images.length ?? 0;
      final int remainingImageSlots = math.max(
        0,
        maxImagesPerTurn - existingImageCount,
      );
      final List<ChatImageInput> effectiveImages =
          images.length <= remainingImageSlots
          ? images
          : images.sublist(0, remainingImageSlots);
      final photoAnchor =
          msg.isUser &&
              msg.hasPhotos &&
              effectiveImages.isNotEmpty &&
              (previousTurnIsSameRole ||
                  (windowIndex + 1 < window.length &&
                      window[windowIndex + 1].isUser &&
                      !window[windowIndex + 1].isRecalled))
          ? (() {
              final startIndex = existingImageCount + 1;
              final photoCount = math.min(
                encodedPhotos[msg.id]?.length ?? 0,
                effectiveImages.length,
              );
              if (photoCount <= 0) return null;
              return photoCount == 1
                  ? '[附图#$startIndex]'
                  : '[附图#$startIndex-#${startIndex + photoCount - 1}]';
            })()
          : null;
      final hasSnapshot =
          !msg.isRecalled && (msg.snapshotIds?.isNotEmpty ?? false);
      final body = [
        if (text.isNotEmpty)
          msg.isUser && msg.voicePath != null
              ? '[语音] $text'
              : msg.callId != null
              ? '[通话] $text'
              : text,
        ?photoAnchor,
        if (hasSnapshot) '[聊天截图]',
        if (msg.sticker case final sticker? when !msg.isRecalled)
          caption(sticker),
      ].join('\n');
      final isAssistantPhoto =
          previousTurnIsSameRole && !msg.isUser && msg.hasPhotos;
      if (body.isEmpty && effectiveImages.isEmpty && !isAssistantPhoto) {
        continue;
      }
      if (!previousTurnIsSameRole) latestUserMessages.clear();
      if (msg.isUser) latestUserMessages.add(text);
      final removedPrevious = previousTurnIsSameRole ? turns.removeLast() : null;
      final String previousText = removedPrevious?.content ?? '';
      final String mergedText = previousText.isEmpty
          ? body
          : (body.isEmpty ? previousText : '$previousText\n$body');
      final int mergedTextBytes =
          (removedPrevious == null ? 0 : previousTextBytes) +
          (previousText.isNotEmpty && body.isNotEmpty ? 1 : 0) +
          LunaChatEngine._utf8ByteLength(body);
      previousTextBytes = mergedTextBytes;
      final List<ChatImageInput> mergedImages = removedPrevious == null
          ? effectiveImages
          : [...removedPrevious.images, ...effectiveImages];
      final int? sourceIndex = quoteSourceIndices[msg.replyToMessageId];
      final source = sourceIndex == null
          ? prefix?.sources[msg.replyToMessageId]
          : sourceIndex < startIdx + windowIndex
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
      final target =
          msg.isUser &&
              !msg.isCallTranscript &&
              (hasTextTarget || effectiveImages.isNotEmpty)
          ? ReplyTargetInput(
              messageId: msg.id,
              afterBytes: mergedTextBytes,
              photoIndex: hasTextTarget
                  ? null
                  : existingImageCount + 1,
            )
          : null;
      final messageTimes =
          removedPrevious?.messageTimes ?? <ChatMessageTimeInput>[];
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
              ? removedPrevious?.replyQuotes
              : [...?removedPrevious?.replyQuotes, quote],
          replyTargets: target == null
              ? removedPrevious?.replyTargets
              : [...?removedPrevious?.replyTargets, target],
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
        retainedStart: absoluteStart,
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
      retainedStart: absoluteStart,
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
          useImg2Img: allMessages.any(
            (m) => m.isUser && m.replyTurnId == turn.id && m.photos.isNotEmpty,
          ),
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
    final quoteIdsToResolve = _prefixes.containsKey(conversationId)
        ? <String>{
            for (final segment in segments) ?segment.quoteId,
            ?imageQuoteId,
            for (final segment in postImageSegments) ?segment.quoteId,
          }
        : const <String>{};
    if (hasImageTask && quoteIdsToResolve.isNotEmpty) {
      final quoteFuture = _resolveReplyQuotes(conversationId, quoteIdsToResolve);
      photo = await _prepareReplyImage(
        turn: turn,
        directive: imageDirective,
        cardId: card.id,
        history: allMessages,
      );
      await quoteFuture;
      if (!_isCurrentReply(turn)) return;
      LunaDiagnostics.record(LunaEvent.imageReady);
    } else {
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
      if (quoteIdsToResolve.isNotEmpty) {
        await _resolveReplyQuotes(conversationId, quoteIdsToResolve);
        if (!_isCurrentReply(turn)) return;
      }
    }
    String? voice;
    if (live.voiceRequested == true && segments.isNotEmpty) {
      voice = await LunaVoice.render(
        conversationId,
        turn.id,
        card.id,
        segments.first.text,
        current: () => _isCurrentReply(turn),
      );
      if (!_isCurrentReply(turn)) return;
      if (voice == null) onToast?.call('语音合成失败，已保留原文', isError: true);
    }
    _stageReply(
      turn,
      segments,
      voicePath: voice,
      snapshotIds: live.snapshotRequested == true
          ? LunaChatMessage.snapshotBefore(window, window.length - 1)
          : null,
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

const int _maxRecallTextCache = 256;
final _recallTextCache = <String, String>{};

String _memoizedRecallHistoryText(String raw) {
  final cached = _recallTextCache[raw];
  if (cached != null) return cached;
  final formatted = assistantRecallHistoryText(raw: raw);
  if (_recallTextCache.length >= _maxRecallTextCache) {
    _recallTextCache.remove(_recallTextCache.keys.first);
  }
  _recallTextCache[raw] = formatted;
  return formatted;
}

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
