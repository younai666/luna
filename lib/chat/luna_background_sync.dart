part of '../luna_chat_engine.dart';

extension _LunaBackgroundSync on LunaChatEngine {
  static const int _maxMergedEventCache = 256;
  static final RegExp _pathSep = RegExp(r'[/\\]');
  static final Expando<Set<String>> _mergedInboxSets = Expando<Set<String>>();

  Set<String> get _mergedInboxSet {
    var set = _mergedInboxSets[this];
    if (set == null) {
      set = <String>{..._mergedInboxEventIds};
      _mergedInboxSets[this] = set;
    }
    return set;
  }

  Future<void> _recordUserActivityAndSyncSchedule(
    String cardId,
    String conversationId,
    DateTime sentAt,
  ) async {
    final nextWake = await LunaRustBridge.recordUserMessageActivity(
      cardId: cardId,
      conversationId: conversationId,
      sentAt: sentAt,
    );
    final cfg = LunaRustBridge.proactiveConfigFor(cardId);
    if (cfg.enabled) {
      await LunaBackgroundBridge.syncProactiveSchedule(
        cardId: cardId,
        enabled: true,
        nextWakeEpochMs: nextWake,
      );
    }
  }

  Map<String, Object?> _buildDetachedJobPayload({
    required String jobId,
    required _LunaReplyTurn turn,
    required CharacterCardDto card,
    required int retainedStart,
    required String? systemPromptOverride,
    required List<ChatTurnInput> turns,
    required ChatInteractionContextDto interactionContext,
    required ChatTimeContextDto? timeContext,
    required String userMessageId,
    required bool userAskedForGif,
    required bool autoGenerateImage,
  }) {
    final now = clock.now();
    Map<String, Object?> encodeImage(ChatImageInput img) => <String, Object?>{
      'mime_type': img.mimeType,
      'is_sticker': ?img.isSticker,
      'source_message_id': ?img.sourceMessageId,
      if (img.filePath case final path?)
        'file_path': path
      else
        'base64_data': img.base64Data,
    };
    Map<String, Object?> encodeQuote(ReplyQuoteInput q) => <String, Object?>{
      'after_bytes': q.afterBytes,
      'source': switch (q.source) {
        ReplyQuoteSource.user => 'user',
        ReplyQuoteSource.assistant => 'assistant',
        ReplyQuoteSource.recalled => 'recalled',
        ReplyQuoteSource.unavailable => 'unavailable',
      },
      'text': q.text,
      'image_count': q.imageCount,
      'target_message_id': ?q.targetMessageId,
      'speaker_name': ?q.speakerName,
    };
    String encodeBubbleKind(ChatBubbleKind kind) => switch (kind) {
      ChatBubbleKind.normal => 'normal',
      ChatBubbleKind.voice => 'voice',
      ChatBubbleKind.call => 'call',
      ChatBubbleKind.systemEvent => 'system_event',
      ChatBubbleKind.recalled => 'recalled',
      ChatBubbleKind.syntheticTrigger => 'synthetic_trigger',
    };
    return <String, Object?>{
      'job_id': jobId,
      if (turn.requestId != null) ...{
        'request_id': turn.requestId,
        'request_process_id': LunaRustBridge.requestProcessId,
      },
      'kind': 'chat_reply',
      'attention': turn.attention.name,
      'ready_to_type_ms': turn.readyToTypeMs,
      'card_id': card.id,
      'conversation_id': turn.conversationId,
      'reply_turn_id': turn.id,
      'user_message_id': userMessageId,
      'user_sent_at_ms': turn.userSentAtMs,
      'user_asked_for_gif': userAskedForGif,
      'retained_start': retainedStart,
      'system_prompt_override': systemPromptOverride,
      'local_time': LunaRustBridge.formatDeviceLocalTime(now),
      'local_offset_minutes': now.timeZoneOffset.inMinutes,
      'auto_generate_image': autoGenerateImage,
      'messages': <Map<String, Object?>>[
        for (final t in turns)
          <String, Object?>{
            'role': t.role,
            'content': t.content,
            'images': <Map<String, Object?>>[
              for (final img in t.images) encodeImage(img),
            ],
            if (t.bubbles case final bubbles?)
              'bubbles': <Map<String, Object?>>[
                for (final b in bubbles)
                  <String, Object?>{
                    'text': b.text,
                    'message_id': ?b.messageId,
                    'sent_at': ?b.sentAt,
                    'kind': encodeBubbleKind(b.kind),
                    'batch_id': ?b.batchId,
                    'is_current_turn': b.isCurrentTurn,
                    'images': <Map<String, Object?>>[
                      for (final img in b.images) encodeImage(img),
                    ],
                    if (b.replyQuote case final q?)
                      'reply_quote': encodeQuote(q),
                    'sticker_caption': ?b.stickerCaption,
                    'photo_caption': ?b.photoCaption,
                    'has_snapshot': b.hasSnapshot,
                    'has_unencoded_photo': b.hasUnencodedPhoto,
                    'sender_name': ?b.senderName,
                    'is_peer': ?b.isPeer,
                    'addressed_names': ?b.addressedNames,
                    'is_mention_all': b.isMentionAll,
                    'local_date': ?b.localDate,
                    'local_hhmm': ?b.localHhmm,
                  },
              ],
            if (t.replyQuotes case final quotes?)
              'reply_quotes': <Map<String, Object?>>[
                for (final q in quotes) encodeQuote(q),
              ],
            if (t.replyTargets case final targets?)
              'reply_targets': <Map<String, Object?>>[
                for (final target in targets)
                  <String, Object?>{
                    'message_id': target.messageId,
                    'after_bytes': target.afterBytes,
                    if (target.photoIndex != null)
                      'photo_index': target.photoIndex,
                  },
              ],
            if (t.messageTimes case final times?)
              'message_times': <Map<String, Object?>>[
                for (final mt in times)
                  <String, Object?>{
                    'after_bytes': mt.afterBytes,
                    if (mt.sentAt != null) 'sent_at': mt.sentAt,
                  },
              ],
          },
      ],
      'interaction_context': <String, Object?>{
        'single_user_message_id': interactionContext.singleUserMessageId,
        'consecutive_reactions': interactionContext.consecutiveReactions,
        'last_recall_at_ms': interactionContext.lastRecallAtMs,
        'user_turns_since_recall': interactionContext.userTurnsSinceRecall,
        if (interactionContext.currentStickers case final stickers?)
          'current_stickers': [
            for (final item in stickers)
              {
                'sticker_id': item.stickerId,
                'file_path': item.filePath,
                'thumb_path': item.thumbPath,
                'mime_type': item.mimeType,
                'is_animated': item.isAnimated,
                'width': item.width,
                'height': item.height,
                'sha256': item.sha256,
                'description': item.description,
              },
          ],
        'previous_ai_sticker_id': ?interactionContext.previousAiStickerId,
        'sticker_feedback_message_id':
            ?interactionContext.stickerFeedbackMessageId,
        'excluded_sticker_ids': ?interactionContext.excludedStickerIds,
        if (interactionContext.recentReactions case final reactions?)
          'recent_reactions': [
            for (final reaction in reactions)
              {
                'from_user': reaction.fromUser,
                'emoji': reaction.emoji,
                'excerpt': reaction.excerpt,
              },
          ],
      },
      if (timeContext != null)
        'time_context': <String, Object?>{
          'is_first_turn': timeContext.isFirstTurn,
          'current_message_at': timeContext.currentMessageAt,
          'previous_message_at': timeContext.previousMessageAt,
          'current_user_text': timeContext.currentUserText,
        },
    };
  }

  void _signalDetachedResult(String jobId) {
    final waiter = _detachedJobCompleters[jobId];
    if (waiter != null && !waiter.isCompleted) waiter.complete();
  }

  Future<void> _waitForDetachedJob(_LunaReplyTurn turn, String jobId) async {
    final completer = _detachedJobCompleters[jobId] = Completer<void>();
    try {
      await _syncBackgroundInboxInternal();
      if (!_isCurrentReply(turn) || turn.stagedFromInbox) return;
      // The job can finish before the watcher is attached. Check the durable
      // inbox again if the Android callback raced submission.
      final status = await LunaBackgroundBridge.getDetachedJobStatus(jobId);
      if (status != null && !status.isRunning) {
        await _syncBackgroundInboxInternal();
        if (!_isCurrentReply(turn) || turn.stagedFromInbox) return;
        if (status.isFailed) {
          throw const _LunaReplyFailure(LunaEvent.chatFailed);
        }
        return;
      }
      await completer.future;
    } finally {
      _detachedJobCompleters.remove(jobId);
    }
  }

  Future<void> _syncBackgroundInboxInternal() async {
    if (_disposed || _historyLoadFailed) return;
    if (_inboxSyncInFlight case final running?) {
      _inboxSyncQueued = true;
      return running;
    }
    final run = () async {
      do {
        _inboxSyncQueued = false;
        await _performInboxSyncPass();
      } while (_inboxSyncQueued && !_disposed && !_historyLoadFailed);
    }();
    _inboxSyncInFlight = run;
    try {
      await run;
    } finally {
      _inboxSyncInFlight = null;
    }
  }

  Future<void> _performInboxSyncPass() async {
    final activeJobs = await _fetchActiveDetachedJobs();
    final events = await LunaRustBridge.listPendingBackgroundInboxEvents();
    if (_disposed) return;
    final clearEpochs = Map<String, int>.of(_clearEpochByCard);
    bool clearedSinceStart(String cardId) =>
        (_clearEpochByCard[cardId] ?? 0) != (clearEpochs[cardId] ?? 0);
    final relevantCards = {
      for (final event in events)
        if (event.kind != 'group_proactive' &&
            event.kind != 'short_followup' &&
            !clearedSinceStart(event.cardId))
          event.cardId,
      for (final job in activeJobs)
        if (job.isRunning) ?job.cardId,
    };
    for (final card in relevantCards) {
      if (clearedSinceStart(card)) continue;
      if (conversationForCard(card) case final chat?) {
        await _ensureConversationHistory(chat.id);
        if (_disposed || clearedSinceStart(card)) continue;
        // A detached job can complete long after its owner scrolled out of
        // the resident page. Do not acknowledge it as missing on that basis.
        final jobs = {
          for (final job in activeJobs)
            if (job.isRunning && job.cardId == card) ?job.replyTurnId,
        };
        while (!_disposed &&
            !clearedSinceStart(card) &&
            _prefixes.containsKey(chat.id)) {
          final rows = _messagesByConversation[chat.id]!;
          if (!events.any(
                (e) => e.cardId == card && _missingDetachedOwner(e),
              ) &&
              jobs.every(
                (id) =>
                    rows.any((m) => (m.replyTurnId ?? m.replyGroupId) == id),
              )) {
            break;
          }
          await _loadOlder(chat.id);
        }
        if (!_disposed &&
            !clearedSinceStart(card) &&
            _prefixes.containsKey(chat.id)) {
          await _resolveReplyQuotes(chat.id, {
            for (final e in events)
              if (e.cardId == card && e.kind != 'group_proactive') ...[
                ?e.replyToMessageId,
                for (final quote in e.segmentQuotes) quote.messageId,
              ],
          });
        }
        if (_disposed) return;
      }
    }
    final runningTurnIds = {
      for (final job in activeJobs)
        if (job.isRunning && job.replyTurnId != null) job.replyTurnId!,
    };
    var historyChanged = false;
    final ackIds = <String>[];
    final groupEvents =
        <String, Map<String, rust_proactive.BackgroundInboxEventDto>>{};
    for (final event in events) {
      if (event.kind == 'group_proactive') {
        (groupEvents[event.conversationId] ??= {})[event.eventId] = event;
        continue;
      }
      if (clearedSinceStart(event.cardId)) {
        ackIds.add(event.eventId);
        continue;
      }
      // The native worker replaces its sprite with an animated GIF before
      // telling Flutter the job is complete.
      final missingOwner = _missingDetachedOwner(event);
      if (!missingOwner &&
          event.generatedImageIsSpriteSheet &&
          runningTurnIds.contains(event.replyTurnId)) {
        continue;
      }
      if (!missingOwner && !_mergedInboxSet.contains(event.eventId)) {
        String? voice;
        if (event.ok &&
            event.voiceRequested == true &&
            event.aiSegments.isNotEmpty &&
            LunaRustBridge.characterCard(event.cardId) != null &&
            event.kind != 'short_followup') {
          bool current() =>
              !_disposed &&
              !clearedSinceStart(event.cardId) &&
              !_missingDetachedOwner(event) &&
              !_mergedInboxSet.contains(event.eventId);
          voice = await LunaVoice.render(
            event.conversationId,
            event.eventId,
            event.cardId,
            event.aiSegments.first,
            current: current,
          );
          if (clearedSinceStart(event.cardId)) {
            ackIds.add(event.eventId);
            continue;
          }
          if (!current()) continue;
          if (voice == null && _foreground && _openCardId == event.cardId) {
            onToast?.call('语音合成失败，已保留原文', isError: true);
          }
        }
        historyChanged = _mergeSingleInboxEvent(event, voice) || historyChanged;
      }
      final lastDue = event.deliveryTiming?.lastOrNull?.deliverAtMs.toInt();
      if (!event.ok ||
          event.kind == 'short_followup' ||
          LunaRustBridge.characterCard(event.cardId) == null ||
          missingOwner ||
          lastDue == null ||
          lastDue <= LunaChatEngine._epochMs()) {
        ackIds.add(event.eventId);
      }
    }
    historyChanged =
        _reconcileRunningDetachedJobs(activeJobs, runningTurnIds) ||
        historyChanged;
    if (historyChanged) _emit();
    if (historyChanged || ackIds.isNotEmpty) {
      await _ackInboxAfterSave(ackIds, _persistChatChanges());
    }
    for (final MapEntry(key: groupId, value: events) in groupEvents.entries) {
      final pending = events.values
          .where((event) => !_mergedInboxSet.contains(event.eventId))
          .toList();
      if (pending.isEmpty) continue;
      try {
        await groupChats.consumeProactiveMessages(groupId, {
          for (final event in pending) ...[
            if (event.groupMessage case final row?) row.messageId,
            if (event.groupReactionMessage case final row?) row.messageId,
          ],
        });
        if (_disposed) return;
        await LunaRustBridge.ackBackgroundInboxEvents(
          pending.map((event) => event.eventId).toList(),
        );
        for (final event in pending) {
          _rememberMergedEventId(event.eventId);
        }
      } catch (_) {
        // Leave the entire group batch available for the next sync pass.
        LunaDiagnostics.record(LunaEvent.backgroundFailed);
      }
    }
  }

  Future<bool> _ackInboxAfterSave(List<String> ids, Future<bool> saved) async {
    final committed = await saved;
    if ((!committed && LunaChatStorage.isPersistenceAvailable) || ids.isEmpty) {
      return false;
    }
    for (final id in ids) {
      _rememberMergedEventId(id);
    }
    await LunaRustBridge.ackBackgroundInboxEvents(ids);
    return true;
  }

  Future<List<LunaNativeDetachedJob>> _fetchActiveDetachedJobs() async {
    final rustJobs = await LunaRustBridge.listRustActiveDetachedJobs();
    return [
      for (final r in rustJobs)
        LunaNativeDetachedJob(
          jobId: r.jobId,
          status: r.status,
          kind: r.kind,
          cardId: r.cardId,
          conversationId: r.conversationId,
          replyTurnId: r.replyTurnId,
          error: r.errorMessage,
          createdAtMs: r.createdAtMs.toInt(),
        ),
    ];
  }

  bool _reconcileRunningDetachedJobs(
    List<LunaNativeDetachedJob> jobs,
    Set<String> runningTurnIds,
  ) {
    final observedCards = <String>{};
    for (final job in jobs) {
      if (!job.isRunning ||
          job.kind == 'short_followup' ||
          job.cardId == null) {
        continue;
      }
      final cardId = job.cardId!;
      if (!observedCards.add(cardId)) continue;
      final session = _replySession(cardId);
      if (session.active == null && session.merging == null) {
        session.observingNativeJob = true;
        session.typing.beginReading(
          job.readyToTypeMs ??
              job.createdAtMs +
                  LunaLocalCadence.readingMs(ReplyAttention.regular, 0, 0),
        );
      }
    }
    for (final session in _replySessions.values) {
      if (session.observingNativeJob &&
          !observedCards.contains(session.cardId)) {
        session.observingNativeJob = false;
        if (session.active == null && session.merging == null) {
          session.typing.stop();
        }
      }
    }

    var changed = false;
    if (runningTurnIds.isEmpty) return changed;
    for (final conv in _conversations) {
      if (conv.isGroup) continue;
      final messages = _messagesByConversation[conv.id];
      if (messages == null) continue;
      final recovered = messages
          .where(
            (m) =>
                m.isUser &&
                m.replyState == LunaReplyState.failed &&
                runningTurnIds.contains(m.replyTurnId ?? m.replyGroupId),
          )
          .toSet();
      if (recovered.isEmpty) continue;
      _stageChatMessages(conv.id, [
        for (final m in messages)
          if (recovered.contains(m))
            m.copyWith(
              replyState: LunaReplyState.pending,
              replyTurnId: m.replyGroupId,
            )
          else
            m,
      ]);
      changed = true;
    }
    return changed;
  }

  void _resumeScheduledReplies() {
    final now = LunaChatEngine._epochMs();
    for (final conv in _conversations) {
      if (conv.isGroup) continue;
      final messages = _messagesByConversation[conv.id];
      if (messages == null) continue;
      final deferred = LunaChatStorage.deferredReplyMessages(messages);
      final session = _replySession(
        conv.characterCardIdOr(LunaRustBridge.defaultCharacterCardId),
      );
      final queued = {
        session.active?.id,
        session.activeInbox?.id,
        ...session.queue.map((turn) => turn.id),
        ...session.inboxQueue.map((turn) => turn.id),
      };
      final deferredTurns = deferred.map((m) => m.replyTurnId!).toSet();
      final recovered = deferredTurns.difference(queued);
      final orphanAiTurns = {
        for (final m in messages)
          if (!m.isUser &&
              !m.replyDeferred &&
              m.replyTurnId != null &&
              !deferredTurns.contains(m.replyTurnId) &&
              !queued.contains(m.replyTurnId))
            m.replyTurnId!,
      };
      if (recovered.isEmpty && orphanAiTurns.isEmpty) continue;
      final affectedOrphans = <String>{...orphanAiTurns};
      _stageChatMessages(conv.id, [
        for (final m in messages)
          if (m.replyDeferred && m.deliveryTiming == null)
            m.copyWith(
              deliveryTiming: ReplyDeliveryTiming(
                typingAtMs: now,
                deliverAtMs: m.sentAtMs ?? now,
              ),
            )
          else if (m.isUser &&
              recovered.contains(m.replyGroupId) &&
              m.replyState == LunaReplyState.failed)
            m.copyWith(
              replyState: LunaReplyState.pending,
              replyTurnId: m.replyGroupId,
            )
          else if (affectedOrphans.contains(m.replyTurnId) ||
              (m.isUser &&
                  m.replyState == LunaReplyState.failed &&
                  affectedOrphans.contains(m.replyGroupId)))
            m.copyWith(
              completeReply: true,
              replyGroupId: m.replyTurnId ?? m.replyGroupId,
            )
          else
            m,
      ]);
      for (final group in recovered) {
        session.inboxQueue.add(
          _LunaReplyTurn(
            session,
            conv.id,
            group,
            useLiveApi: false,
            fromInbox: true,
          )..stagedFromInbox = true,
        );
      }
      if (recovered.isNotEmpty) _drainReplyQueue(session);
    }
    if (_pendingHistoryEdits.isNotEmpty) unawaited(_persistChatChanges());
  }

  void _rememberMergedEventId(String eventId) {
    final set = _mergedInboxSet;
    if (set.contains(eventId)) return;
    set.add(eventId);
    _mergedInboxEventIds.add(eventId);
    while (set.length > _maxMergedEventCache) {
      set.remove(set.first);
    }
    while (_mergedInboxEventIds.length > _maxMergedEventCache) {
      _mergedInboxEventIds.removeAt(0);
    }
  }

  String _ensureConversationForInbox(
    rust_proactive.BackgroundInboxEventDto event,
  ) {
    final existing = conversationForCard(event.cardId);
    if (existing != null) return existing.id;
    final desiredId = event.conversationId.trim();
    final convId =
        desiredId.isNotEmpty && !_conversations.any((c) => c.id == desiredId)
        ? desiredId
        : 'chat_${++_conversationSeq}';
    _conversationSeq = math.max(_conversationSeq, _extractChatSeq(convId) ?? 0);
    final title = (event.userText ?? event.aiSegments.firstOrNull ?? '')
        .replaceAll('\n', ' ')
        .trim();
    _conversations.insert(
      0,
      LunaConversationSummary(
        id: convId,
        title: title.isEmpty
            ? LunaRustBridge.displayNameFor(event.cardId)
            : title.runes.length > 26
            ? '${String.fromCharCodes(title.runes.take(26))}…'
            : title,
        characterCardId: event.cardId,
      ),
    );
    _messagesByConversation[convId] = const [];
    if (event.cardId == _activeCardId) _activeConversationId = convId;
    return convId;
  }

  static int? _extractChatSeq(String convId) {
    if (!convId.startsWith('chat_')) return null;
    return int.tryParse(convId.substring(5));
  }

  bool _missingDetachedOwner(rust_proactive.BackgroundInboxEventDto event) {
    if (event.kind != 'detached_reply') return false;
    final turnId = event.replyTurnId;
    final ownerId = event.userMessageId;
    if ((turnId == null || turnId.isEmpty) && ownerId == null) return false;
    final conversation = conversationForCard(event.cardId);
    if (conversation == null) return true;
    final messages = _messagesByConversation[conversation.id]!;
    return !messages.any(
      (m) =>
          m.isUser &&
          (turnId != null && turnId.isNotEmpty
              ? (m.replyTurnId ?? m.replyGroupId) == turnId
              : m.id == ownerId),
    );
  }

  bool _mergeSingleInboxEvent(
    rust_proactive.BackgroundInboxEventDto event,
    String? voicePath,
  ) {
    // An older Android build could leave an unshown continuation in SQLite.
    if (event.kind == 'short_followup' ||
        LunaRustBridge.characterCard(event.cardId) == null) {
      return false;
    }
    final convId = _ensureConversationForInbox(event);
    final current = [..._messagesByConversation[convId]!];
    final session = _replySession(event.cardId);
    final groupId = event.replyTurnId ?? event.eventId;
    final active = session.active;
    final localTurn = active?.id == groupId && active?.detachedJobId != null
        ? active
        : null;
    if (localTurn?.stagedFromInbox == true) return false;
    if (current.any((m) => !m.isUser && m.replyGroupId == groupId)) {
      // A restarted engine may already own this event's deferred bubbles.
      final queued = [?session.active, ?session.activeInbox, ...session.queue, ...session.inboxQueue];
      var foundQueued = false;
      for (final staged in queued) {
        if (staged.id == groupId) {
          staged.inboxEventId = event.eventId;
          foundQueued = true;
        }
      }
      final hasDeferred = current.any(
        (m) => m.replyTurnId == groupId && m.replyDeferred,
      );
      if (!foundQueued && !hasDeferred) {
        var healed = false;
        for (var i = 0; i < current.length; i++) {
          final m = current[i];
          if (m.replyTurnId == groupId ||
              (m.isUser &&
                  m.replyState == LunaReplyState.failed &&
                  m.replyGroupId == groupId)) {
            current[i] = m.copyWith(
              completeReply: true,
              replyGroupId: groupId,
            );
            healed = true;
          }
        }
        if (healed) {
          _stageChatMessages(convId, current);
          return true;
        }
      }
      return false;
    }

    final quickReply = event.kind == 'quick_reply';
    final incomingId = event.userMessageId;
    int owner = current.lastIndexWhere(
      (m) =>
          m.isUser &&
          (m.replyTurnId == groupId ||
              m.replyGroupId == groupId ||
              (!quickReply && m.id == incomingId)),
    );
    if (event.userText case final text? when quickReply && owner < 0) {
      final sentAt = event.userSentAtMs?.toInt() ?? event.createdAtMs.toInt();
      final String id;
      if (incomingId != null && !current.any((m) => m.id == incomingId)) {
        _messageSeq = math.max(
          _messageSeq,
          LunaChatStorage.messageSequence(incomingId) ?? 0,
        );
        id = incomingId;
      } else {
        id = 'msg_${++_messageSeq}';
      }
      owner = current.length;
      current.add(
        LunaChatMessage(
          id: id,
          sender: LunaMessageSender.user,
          text: text,
          sentAtMs: sentAt,
          sentAtOffsetMinutes: event.localOffsetMinutes,
          localDate: _localDateFromMs(sentAt, event.localOffsetMinutes),
          replyGroupId: groupId,
          replyTurnId: groupId,
          replyState: LunaReplyState.pending,
        ),
      );
    }

    if (!event.ok) {
      var changed = false;
      if (owner >= 0) {
        for (final (i, message) in current.indexed) {
          if (message.isUser &&
              (i == owner ||
                  message.replyTurnId == groupId ||
                  (message.replyState != null &&
                      message.replyGroupId == groupId))) {
            current[i] = message.markReplyFailed();
            changed = true;
          }
        }
        if (changed) _stageChatMessages(convId, current);
      }
      if (localTurn != null) {
        localTurn.stagedFromInbox = true;
        localTurn.failureDetail = event.errorMessage;
        localTurn.detachedErrorEvent = event.kind == 'detached_image'
            ? LunaEvent.imageFailed
            : LunaDiagnostics.chatFailureFor(0, event.errorMessage);
        _signalDetachedResult(localTurn.detachedJobId!);
      } else if (event.kind == 'detached_image') {
        LunaDiagnostics.record(LunaEvent.imageFailed);
      }
      return changed;
    }

    final LunaPickedPhoto? photo = switch (event.generatedImagePath) {
      final path? when path.isNotEmpty => LunaPickedPhoto(
        path: path,
        name: path.split(_pathSep).last,
      ),
      _ => null,
    };
    if (photo != null) {
      LunaDiagnostics.record(LunaEvent.imageReady);
    } else if (event.imageFailed == true) {
      LunaDiagnostics.record(LunaEvent.imageFailed);
      if (_foreground && _openCardId == event.cardId) {
        onToast?.call('图片生成失败，请稍后重试', isError: true);
      }
    }
    final sticker = event.sticker == null
        ? null
        : LunaStickerAttachment.fromMedia(event.sticker!);
    final (
      segments: pre,
      postImageSegments: post,
      :imageQuoteId,
      :recall,
    ) = _visibleReply(
      event.aiSegments,
      event.postImageSegments,
      hasImage: photo != null || sticker != null,
      segmentQuotes: event.segmentQuotes.isEmpty ? null : event.segmentQuotes,
      legacyQuoteId: event.replyToMessageId,
      recallPlan: event.recallDirective,
    );
    final snapshot = event.snapshotRequested == true
        ? LunaChatMessage.snapshotBefore(current, owner)
        : null;
    LunaChatMessage bubble({
      String text = '',
      LunaPickedPhoto? image,
      LunaStickerAttachment? sticker,
      String? quote,
      String? draft,
      String? voice,
      List<String>? snapshotIds,
    }) => LunaChatMessage(
      voicePath: voice,
      snapshotIds: snapshotIds,
      id: 'msg_${++_messageSeq}',
      sender: LunaMessageSender.ai,
      text: text,
      photos: image == null ? const [] : [image],
      sticker: sticker,
      sentAtOffsetMinutes: event.localOffsetMinutes,
      replyToMessageId: _validAiReplySource(convId, quote),
      recall: draft == null ? null : (text: draft, atMs: 0),
      replyGroupId: groupId,
      replyTurnId: groupId,
      replyDeferred: true,
    );
    final bubbles = [
      for (final (i, segment) in pre.indexed) ...[
        if (recall != null && i == recall.precedingSegments)
          bubble(draft: recall.draft),
        bubble(
          text: segment.text,
          voice: i == 0 ? voicePath : null,
          snapshotIds: i == pre.length - 1 ? snapshot : null,
          quote: segment.quoteId,
        ),
      ],
      if (photo != null) bubble(image: photo, quote: imageQuoteId),
      if (sticker != null) bubble(sticker: sticker, quote: imageQuoteId),
      for (final segment in post)
        bubble(text: segment.text, quote: segment.quoteId),
    ];

    final turn =
        localTurn ??
        _LunaReplyTurn(
          session,
          convId,
          groupId,
          useLiveApi: false,
          fromInbox: true,
        );
    turn.stagedFromInbox = true;
    turn.cachedInputTokens = event.cachedInputTokens;
    turn.totalInputTokens = event.totalInputTokens;
    if ((event.deliveryTiming?.lastOrNull?.deliverAtMs.toInt() ?? 0) >
        LunaChatEngine._epochMs()) {
      turn.inboxEventId = event.eventId;
    }
    final canFollowup =
        event.followupDelaySec != null &&
        bubbles.isNotEmpty &&
        (localTurn != null ||
            (event.kind == 'detached_reply' &&
                _foreground &&
                _openCardId == event.cardId &&
                session.active == null &&
                session.queue.isEmpty));
    if (canFollowup) {
      turn.followupDelay = event.followupDelaySec;
      turn.sustain = event.followupSustain == true;
      if (_foreground &&
          _openCardId == event.cardId &&
          _followupAnchor == null) {
        _followupAnchor = turn.id;
        _followupStarted = null;
        _followupSustain = turn.sustain;
        _followupRounds = 0;
      }
    }

    final reaction = event.reactionEmoji;
    if (recall == null &&
        reaction != null &&
        reaction.isNotEmpty &&
        owner >= 0) {
      if (bubbles.isEmpty) {
        current[owner] = current[owner].copyWith(reactionEmoji: reaction);
      } else {
        bubbles[0] = bubbles[0].copyWith(reactionEmoji: reaction);
      }
    }

    // Legacy inbox rows have already completed delivery. Their event time was
    // the only timestamp recorded by old versions.
    final timing = event.deliveryTiming;
    if (timing != null && timing.length != bubbles.length) {
      LunaDiagnostics.record(LunaEvent.backgroundFailed);
    }
    for (final (i, message) in bubbles.indexed) {
      final oldTimestamp = event.createdAtMs.toInt() + i;
      bubbles[i] = message.copyWith(
        deliveryTiming: timing != null && timing.length == bubbles.length
            ? timing[i]
            : ReplyDeliveryTiming(
                typingAtMs: oldTimestamp,
                deliverAtMs: oldTimestamp,
              ),
      );
    }
    if (owner >= 0) {
      for (final (i, message) in current.indexed) {
        if (message.isUser &&
            (i == owner ||
                message.replyTurnId == groupId ||
                (message.replyState != null &&
                    message.replyGroupId == groupId))) {
          current[i] = message.copyWith(
            replyTurnId: groupId,
            replyState: LunaReplyState.pending,
          );
        }
      }
      current.insertAll(owner + 1, bubbles);
    } else {
      current.addAll(bubbles);
    }
    _stageChatMessages(convId, current);
    if (localTurn != null) {
      _signalDetachedResult(localTurn.detachedJobId!);
    } else {
      session.inboxQueue.add(turn);
      _drainReplyQueue(session);
    }
    return true;
  }

  static String _localDateFromMs(int sentAtMs, int offsetMinutes) {
    final local = DateTime.fromMillisecondsSinceEpoch(
      sentAtMs,
      isUtc: true,
    ).add(Duration(minutes: offsetMinutes));
    if (local.year < 0 || local.year > 9999) return '';
    return local.toIso8601String().substring(0, 10);
  }
}
