part of 'main.dart';

extension _LunaBackgroundSync on LunaChatEngine {
  static const int _maxMergedEventCache = 256;

  bool get _hasRunningDetachedForActiveRole {
    final activeId = _activeCardId;
    if (activeId == null) return false;
    return _runningDetachedJobIdsByCard.containsKey(activeId);
  }

  void _refreshTopPillForCurrentRole() {
    if (_disposed) return;
    if (_activeReplyTurn != null || _mergingReplyTurn?.readingStarted == true) {
      return;
    }
    if (_hasRunningDetachedForActiveRole && _openCardId == _activeCardId) {
      topPillStatus.value = LunaTopPillStatus.typing;
    } else if (_activeReplyTurn == null) {
      topPillStatus.value = LunaTopPillStatus.idle;
    }
  }

  Future<void> _recordUserActivityAndSyncSchedule(
    String cardId,
    String conversationId,
  ) async {
    final nextWake = await LunaRustBridge.recordUserMessageActivity(
      cardId: cardId,
      conversationId: conversationId,
    );
    final cfg = LunaRustBridge.proactiveConfigFor(cardId);
    if (cfg.enabled) {
      await LunaBackgroundBridge.syncProactiveSchedule(
        cardId: cardId,
        enabled: true,
        nextWakeEpochMs: nextWake ?? cfg.nextWakeAtMs,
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
    final now = DateTime.now();
    return <String, Object?>{
      'job_id': jobId,
      'kind': turn.followup == null ? 'chat_reply' : 'short_followup',
      if (turn.followup != null) ...{
        'request_id': _replyRequest,
        'request_process_id': pid,
      },
      'card_id': card.id,
      'conversation_id': turn.conversationId,
      'reply_turn_id': turn.id,
      'user_message_id': userMessageId,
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
              for (final img in t.images)
                <String, Object?>{
                  'mime_type': img.mimeType,
                  'base64_data': img.base64Data,
                },
            ],
            if (t.replyQuotes case final quotes?)
              'reply_quotes': <Map<String, Object?>>[
                for (final q in quotes)
                  <String, Object?>{
                    'after_bytes': q.afterBytes,
                    'source': switch (q.source) {
                      ReplyQuoteSource.user => 'user',
                      ReplyQuoteSource.assistant => 'assistant',
                      ReplyQuoteSource.recalled => 'recalled',
                      ReplyQuoteSource.unavailable => 'unavailable',
                    },
                    'text': q.text,
                    'image_count': q.imageCount,
                  },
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
        if (turn.followup case final state?)
          'short_followup': {
            'elapsed_sec': state.elapsedSec,
            'budget_sec': state.budgetSec,
            'sustain': state.sustain,
            'wrap_up': state.wrapUp,
          },
        'single_user_message_id': interactionContext.singleUserMessageId,
        'consecutive_reactions': interactionContext.consecutiveReactions,
        'last_recall_at_ms': interactionContext.lastRecallAtMs,
        'user_turns_since_recall': interactionContext.userTurnsSinceRecall,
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

  Future<void> _ackDeliveredFollowup(String id) async {
    // The inbox is the crash-recovery source until visible history is durable.
    if (await _persistChatHistory() ||
        !LunaChatStorage.isPersistenceAvailable) {
      _rememberMergedEventId(id);
      await LunaRustBridge.ackBackgroundInboxEvents([id]);
    }
  }

  void _signalDetachedResult(String jobId) {
    final waiter = _detachedJobCompleters[jobId];
    if (waiter != null && !waiter.isCompleted) waiter.complete();
  }

  Future<void> _waitForDetachedJob({
    required _LunaReplyTurn turn,
    required String jobId,
    required int gen,
  }) async {
    final completer = Completer<void>();
    _detachedJobCompleters[jobId] = completer;

    // Immediately sync in case the job already completed before the listener attached.
    await _syncBackgroundInboxInternal(fromBackground: false);
    if (turn.completedDirectlyFromInbox || turn.stagedFromInbox) {
      _detachedJobCompleters.remove(jobId);
      if (!completer.isCompleted) completer.complete();
      return;
    }

    // Also poll once after checking active status in case a native callback was missed.
    final status =
        await LunaBackgroundBridge.getDetachedJobStatus(jobId) ??
        await _toNativeJob(
          await LunaRustBridge.getRustDetachedJobStatus(jobId),
        );
    if (status != null && !status.isRunning) {
      await _syncBackgroundInboxInternal(fromBackground: false);
      if (turn.completedDirectlyFromInbox || turn.stagedFromInbox) {
        _detachedJobCompleters.remove(jobId);
        if (!completer.isCompleted) completer.complete();
        return;
      }
      if (status.isFailed) {
        _detachedJobCompleters.remove(jobId);
        if (!completer.isCompleted) completer.complete();
        throw const _LunaReplyFailure(LunaEvent.chatFailed);
      }
    }

    await completer.future;
    _detachedJobCompleters.remove(jobId);
  }

  Future<LunaNativeDetachedJob?> _toNativeJob(
    rust_proactive.DetachedJobStatusDto? dto,
  ) async {
    if (dto == null) return null;
    return LunaNativeDetachedJob(
      jobId: dto.jobId,
      status: dto.status,
      kind: dto.kind,
      cardId: dto.cardId,
      conversationId: dto.conversationId,
      replyTurnId: dto.replyTurnId,
      error: dto.errorMessage,
    );
  }

  Future<void> _syncBackgroundInboxInternal({
    required bool fromBackground,
  }) async {
    if (_disposed || _historyLoadFailed) return;
    if (_inboxSyncInFlight != null) {
      _inboxSyncQueued = true;
      _inboxSyncQueuedFromBackground |= fromBackground;
      return _inboxSyncInFlight!;
    }
    var currentFromBackground = fromBackground;
    final run = () async {
      while (!_disposed && !_historyLoadFailed) {
        _inboxSyncQueued = false;
        final bool deliverImmediately =
            currentFromBackground || _inboxSyncQueuedFromBackground;
        _inboxSyncQueuedFromBackground = false;
        await _performInboxSyncPass(fromBackground: deliverImmediately);
        if (!_inboxSyncQueued) break;
        currentFromBackground = _inboxSyncQueuedFromBackground;
      }
    }();
    _inboxSyncInFlight = run;
    try {
      await run;
    } finally {
      if (identical(_inboxSyncInFlight, run)) {
        _inboxSyncInFlight = null;
      }
    }
  }

  Future<void> _performInboxSyncPass({required bool fromBackground}) async {
    final activeJobs = await _fetchActiveDetachedJobs();
    final runningJobIds = <String>{
      for (final j in activeJobs)
        if (j.isRunning) j.jobId,
    };
    final events = await LunaRustBridge.listPendingBackgroundInboxEvents();
    if (_disposed) return;

    bool historyChanged = false;
    final List<String> ackIds = <String>[];
    final Set<String> touchedConversations = <String>{};

    for (final event in events) {
      // Wait for Kotlin LunaGifEncoder + nativeFinalizeInboxMedia when a sprite
      // sheet is still being encoded by an active job.
      if (event.ok &&
          event.generatedImageIsSpriteSheet &&
          event.replyTurnId != null &&
          runningJobIds.contains('job_${event.replyTurnId}')) {
        continue;
      }

      if (_mergedInboxEventIds.contains(event.eventId)) {
        ackIds.add(event.eventId);
        continue;
      }

      final result = _mergeSingleInboxEvent(
        event,
        fromBackground: fromBackground,
      );
      if (result.changed) {
        historyChanged = true;
      }
      if (result.conversationId != null) {
        touchedConversations.add(result.conversationId!);
      }
      if (result.shouldAck) {
        ackIds.add(event.eventId);
      }
    }

    if (_reconcileRunningDetachedJobs(activeJobs)) {
      historyChanged = true;
    }

    if (!fromBackground && !_chatPaused) {
      if (_clearOrphanedDeferredMessages(activeJobs)) {
        historyChanged = true;
      }
    }

    if (historyChanged) {
      // Persist to chat_history.json FIRST before acknowledging SQLite inbox
      // events so stale snapshots can NEVER lose or overwrite background messages.
      final bool saved = await _persistChatHistory();
      if ((saved || !LunaChatStorage.isPersistenceAvailable) &&
          ackIds.isNotEmpty) {
        for (final id in ackIds) {
          _rememberMergedEventId(id);
        }
        await LunaRustBridge.ackBackgroundInboxEvents(ackIds);
      }
      for (final convId in touchedConversations) {
        _scheduleMaintenance(convId);
      }
      _emit();
    } else if (ackIds.isNotEmpty) {
      await LunaRustBridge.ackBackgroundInboxEvents(ackIds);
    }

    _refreshTopPillForCurrentRole();
  }

  Future<List<LunaNativeDetachedJob>> _fetchActiveDetachedJobs() async {
    final bridgeJobs = await LunaBackgroundBridge.listActiveDetachedJobs();
    final rustJobs = await LunaRustBridge.listRustActiveDetachedJobs();
    final byId = <String, LunaNativeDetachedJob>{};
    for (final r in rustJobs) {
      byId[r.jobId] = LunaNativeDetachedJob(
        jobId: r.jobId,
        status: r.status,
        kind: r.kind,
        cardId: r.cardId,
        conversationId: r.conversationId,
        replyTurnId: r.replyTurnId,
        error: r.errorMessage,
      );
    }
    for (final b in bridgeJobs) {
      byId[b.jobId] = b;
    }
    return byId.values.toList(growable: false);
  }

  bool _reconcileRunningDetachedJobs(List<LunaNativeDetachedJob> activeJobs) {
    bool changed = false;
    _runningDetachedJobIdsByCard.clear();
    final runningTurnIds = <String, String>{};
    for (final job in activeJobs) {
      if (!job.isRunning) continue;
      if (job.cardId case final cardId? when cardId.isNotEmpty) {
        (_runningDetachedJobIdsByCard[cardId] ??= <String>{}).add(job.jobId);
      }
      if (job.replyTurnId case final turnId? when turnId.isNotEmpty) {
        runningTurnIds[turnId] = job.jobId;
      }
    }

    if (runningTurnIds.isEmpty) return false;
    for (final entry in _messagesByConversation.entries) {
      final msgs = entry.value;
      bool convChanged = false;
      final updated = <LunaChatMessage>[];
      for (final msg in msgs) {
        final groupOrTurn = msg.replyTurnId ?? msg.replyGroupId;
        if (msg.isUser &&
            msg.replyState == LunaReplyState.failed &&
            groupOrTurn != null &&
            runningTurnIds.containsKey(groupOrTurn)) {
          convChanged = true;
          updated.add(
            msg.copyWith(
              replyState: LunaReplyState.pending,
              replyTurnId: groupOrTurn,
            ),
          );
        } else {
          updated.add(msg);
        }
      }
      if (convChanged) {
        changed = true;
        _messagesByConversation[entry.key] = List<LunaChatMessage>.unmodifiable(
          updated,
        );
      }
    }
    return changed;
  }

  bool _clearOrphanedDeferredMessages(List<LunaNativeDetachedJob> activeJobs) {
    final runningTurns = <String>{
      for (final j in activeJobs)
        if (j.isRunning && j.replyTurnId != null) j.replyTurnId!,
    };
    final activeTurnId = _activeReplyTurn?.id;
    bool changed = false;
    for (final entry in _messagesByConversation.entries) {
      final msgs = entry.value;
      if (!msgs.any((m) => m.replyDeferred)) continue;
      bool convChanged = false;
      final updated = <LunaChatMessage>[];
      for (final msg in msgs) {
        final turnId = msg.replyTurnId;
        if (msg.replyDeferred &&
            turnId != null &&
            turnId != activeTurnId &&
            !runningTurns.contains(turnId)) {
          convChanged = true;
          updated.add(
            msg.copyWith(
              completeReply: true,
              sentAtMs: msg.sentAtMs ?? DateTime.now().millisecondsSinceEpoch,
            ),
          );
        } else {
          updated.add(msg);
        }
      }
      if (convChanged) {
        changed = true;
        _messagesByConversation[entry.key] = List<LunaChatMessage>.unmodifiable(
          updated,
        );
      }
    }
    return changed;
  }

  void _rememberMergedEventId(String eventId) {
    _mergedInboxEventIds.add(eventId);
    while (_mergedInboxEventIds.length > _maxMergedEventCache) {
      _mergedInboxEventIds.remove(_mergedInboxEventIds.first);
    }
  }

  String _ensureConversationForInbox(
    rust_proactive.BackgroundInboxEventDto event,
  ) {
    final existing = conversationForCard(event.cardId);
    if (existing != null) return existing.id;

    final String desiredId = event.conversationId.trim();
    String convId;
    if (desiredId.isNotEmpty && !_conversations.any((c) => c.id == desiredId)) {
      convId = desiredId;
      final parsedSeq = _extractChatSeq(convId);
      if (parsedSeq != null && parsedSeq > _conversationSeq) {
        _conversationSeq = parsedSeq;
      }
    } else {
      convId = 'chat_${++_conversationSeq}';
    }

    final title = (event.userText ?? event.aiSegments.firstOrNull ?? '')
        .replaceAll('\n', ' ')
        .trim();
    final summaryTitle = title.isNotEmpty
        ? (title.runes.length > 26
              ? '${String.fromCharCodes(title.runes.take(26))}…'
              : title)
        : LunaRustBridge.displayNameFor(event.cardId);

    _conversations.insert(
      0,
      LunaConversationSummary(
        id: convId,
        title: summaryTitle,
        characterCardId: event.cardId,
        hasUnread:
            event.silentCompletion != true &&
            (_openCardId != event.cardId || _chatPaused),
      ),
    );
    _messagesByConversation[convId] = const <LunaChatMessage>[];
    return convId;
  }

  static int? _extractChatSeq(String convId) {
    if (!convId.startsWith('chat_')) return null;
    return int.tryParse(convId.substring(5));
  }

  ({bool changed, bool shouldAck, String? conversationId})
  _mergeSingleInboxEvent(
    rust_proactive.BackgroundInboxEventDto event, {
    required bool fromBackground,
  }) {
    if (LunaRustBridge.characterCard(event.cardId) == null) {
      return (changed: false, shouldAck: true, conversationId: null);
    }

    final isFollowup = event.kind == 'short_followup';
    if (isFollowup) {
      final history = _messagesByConversation[event.conversationId];
      final lastUser = history?.where((m) => m.isUser).lastOrNull;
      if (lastUser == null ||
          (lastUser.id != event.userMessageId &&
              !(lastUser.interjectedDuringReplyId == event.replyTurnId &&
                  _activeReplyTurn?.id == event.replyTurnId))) {
        return (changed: false, shouldAck: true, conversationId: null);
      }
    }
    final convId = _ensureConversationForInbox(event);
    final current = List<LunaChatMessage>.from(
      _messagesByConversation[convId] ?? const <LunaChatMessage>[],
    );

    final activeTurn = _activeReplyTurn;
    final bool matchesActiveDetachedTurn =
        activeTurn != null &&
        activeTurn.detachedJobId != null &&
        event.replyTurnId != null &&
        activeTurn.id == event.replyTurnId;

    if (matchesActiveDetachedTurn && isFollowup && activeTurn.stagedFromInbox) {
      return (changed: false, shouldAck: false, conversationId: null);
    }
    // 1. Handle failed detached turn or failed quick reply.
    if (!event.ok) {
      bool changed = false;
      if (event.kind == 'quick_reply' &&
          event.userText != null &&
          event.userText!.trim().isNotEmpty) {
        final userId = (event.userMessageId ?? '').trim().isNotEmpty
            ? event.userMessageId!.trim()
            : 'msg_${++_messageSeq}';
        if (!current.any((m) => m.id == userId)) {
          final sentMs =
              event.userSentAtMs?.toInt() ?? event.createdAtMs.toInt();
          current.add(
            LunaChatMessage(
              id: userId,
              sender: LunaMessageSender.user,
              text: event.userText!.trim(),
              sentAtMs: sentMs,
              sentAtOffsetMinutes: event.localOffsetMinutes,
              localDate: _localDateFromMs(sentMs, event.localOffsetMinutes),
              replyGroupId: event.eventId,
              replyState: LunaReplyState.failed,
            ),
          );
          changed = true;
        }
      } else if (event.replyTurnId case final turnId?) {
        for (int i = 0; i < current.length; i++) {
          final m = current[i];
          if (m.isUser &&
              (m.replyTurnId == turnId || m.replyGroupId == turnId) &&
              m.replyState != LunaReplyState.failed) {
            current[i] = m.copyWith(
              replyState: LunaReplyState.failed,
              replyGroupId: turnId,
              completeReply: true,
            );
            changed = true;
          }
        }
      }

      if (changed) {
        _messagesByConversation[convId] = List<LunaChatMessage>.unmodifiable(
          current,
        );
      }
      if (matchesActiveDetachedTurn) {
        activeTurn.completedDirectlyFromInbox = true;
        activeTurn.detachedErrorEvent = LunaDiagnostics.chatFailureFor(
          0,
          event.errorMessage,
        );
        _signalDetachedResult(activeTurn.detachedJobId!);
      }
      return (
        changed: changed,
        shouldAck: true,
        conversationId: changed ? convId : null,
      );
    }

    // 2. Check idempotency for already-merged events.
    final String? replyTurnId = event.replyTurnId?.trim();
    if (replyTurnId != null &&
        replyTurnId.isNotEmpty &&
        !isFollowup &&
        current.any((m) => !m.isUser && m.replyGroupId == replyTurnId)) {
      if (matchesActiveDetachedTurn) {
        activeTurn.completedDirectlyFromInbox = true;
        _signalDetachedResult(activeTurn.detachedJobId!);
      }
      return (changed: false, shouldAck: true, conversationId: null);
    }
    if (event.kind == 'proactive' &&
        current.any((m) => !m.isUser && m.replyGroupId == event.eventId)) {
      return (changed: false, shouldAck: true, conversationId: null);
    }

    // 3. For `quick_reply`, insert the user quick-reply bubble first if absent.
    String? quickReplyUserId;
    if (event.kind == 'quick_reply' &&
        event.userText != null &&
        event.userText!.trim().isNotEmpty) {
      final candidateId = (event.userMessageId ?? '').trim().isNotEmpty
          ? event.userMessageId!.trim()
          : 'msg_${++_messageSeq}';
      quickReplyUserId = candidateId;
      if (!current.any((m) => m.id == candidateId)) {
        final sentMs = event.userSentAtMs?.toInt() ?? event.createdAtMs.toInt();
        current.add(
          LunaChatMessage(
            id: candidateId,
            sender: LunaMessageSender.user,
            text: event.userText!.trim(),
            sentAtMs: sentMs,
            sentAtOffsetMinutes: event.localOffsetMinutes,
            localDate: _localDateFromMs(sentMs, event.localOffsetMinutes),
            replyGroupId: event.eventId,
          ),
        );
      }
    }

    // 4. Build AI segments, image attachment, quotes, recall, and reaction.
    final cleanedPre = event.aiSegments
        .map(LunaDirectiveSanitizer.sanitizeAssistantVisibleText)
        .toList(growable: false);
    final cleanedPost = event.postImageSegments
        .map(LunaDirectiveSanitizer.sanitizeAssistantVisibleText)
        .toList(growable: false);
    final imagePath = event.generatedImagePath?.trim() ?? '';
    final LunaPickedPhoto? photo = imagePath.isNotEmpty
        ? LunaPickedPhoto(
            path: imagePath,
            name: imagePath.split(RegExp(r'[/\\]')).last,
          )
        : null;
    final bool hasImage = photo != null;

    final Map<int?, String> quoteIds = <int?, String>{};
    final int textSegmentCount = cleanedPre.length + cleanedPost.length;
    if (event.segmentQuotes.isNotEmpty) {
      for (final q in event.segmentQuotes) {
        final idx = q.segmentIndex;
        if (idx == null || (idx >= 0 && idx < textSegmentCount)) {
          quoteIds.putIfAbsent(idx, () => q.messageId);
        }
      }
    } else if (event.replyToMessageId case final legacyId?) {
      final firstText = cleanedPre.indexWhere((t) => t.isNotEmpty);
      if (firstText >= 0) {
        quoteIds[firstText] = legacyId;
      } else if (hasImage) {
        quoteIds[null] = legacyId;
      } else {
        final firstPost = cleanedPost.indexWhere((t) => t.isNotEmpty);
        if (firstPost >= 0) {
          quoteIds[cleanedPre.length + firstPost] = legacyId;
        }
      }
    }

    final postSegments = [
      for (final (i, text) in cleanedPost.indexed)
        if (text.isNotEmpty)
          (text: text, quoteId: quoteIds[cleanedPre.length + i]),
    ];
    final preSegments = [
      for (final (i, text) in cleanedPre.indexed)
        if (text.isNotEmpty) (text: text, quoteId: quoteIds[i]),
      if (!hasImage) ...postSegments,
    ];

    RecallDirectiveDto? recall;
    if (event.recallDirective case final plan? when !hasImage) {
      final draft = LunaDirectiveSanitizer.sanitizeAssistantVisibleText(
        plan.draft,
      );
      final before = plan.precedingSegments;
      if (draft.isNotEmpty &&
          before < cleanedPre.length &&
          cleanedPre.skip(before).any((s) => s.isNotEmpty)) {
        recall = RecallDirectiveDto(
          draft: draft,
          precedingSegments: cleanedPre
              .take(before)
              .where((s) => s.isNotEmpty)
              .length,
        );
      }
    }

    final String reaction = recall == null
        ? (event.reactionEmoji?.trim() ?? '')
        : '';

    final bool stageForForegroundAnimation =
        !fromBackground &&
        !_chatPaused &&
        _openCardId == event.cardId &&
        matchesActiveDetachedTurn;

    final String groupId = (replyTurnId != null && replyTurnId.isNotEmpty)
        ? replyTurnId
        : event.eventId;
    final int baseSentMs = event.createdAtMs.toInt();
    final String localDate = _localDateFromMs(
      baseSentMs,
      event.localOffsetMinutes,
    );

    String? validQuote(String? id) {
      if (id == null) return null;
      final source = current.where((m) => m.id == id).firstOrNull;
      return source != null && source.isUser && !source.isRecalled ? id : null;
    }

    if (stageForForegroundAnimation) {
      if (hasImage || preSegments.isNotEmpty) {
        activeTurn.followupDelay = event.followupDelaySec;
      }
      activeTurn.sustain = event.followupSustain == true;
      _typingRhythm.apply(event.typingRhythm);
      final staged = <LunaChatMessage>[];
      LunaChatMessage buildStaged({
        String text = '',
        LunaPickedPhoto? photo,
        String? replyTo,
        ({String text, int atMs})? recall,
      }) => LunaChatMessage(
        id: 'msg_${++_messageSeq}',
        sender: LunaMessageSender.ai,
        text: text,
        photos: photo == null ? const [] : [photo],
        replyToMessageId: replyTo,
        recall: recall,
        replyGroupId: activeTurn.id,
        replyTurnId: activeTurn.id,
        replyDeferred: true,
      );

      for (final (i, seg) in preSegments.indexed) {
        if (recall != null && i == recall.precedingSegments) {
          staged.add(buildStaged(recall: (text: recall.draft, atMs: 0)));
        }
        staged.add(
          buildStaged(text: seg.text, replyTo: validQuote(seg.quoteId)),
        );
      }
      if (photo != null) {
        staged.add(
          buildStaged(photo: photo, replyTo: validQuote(quoteIds[null])),
        );
        for (final seg in postSegments) {
          staged.add(
            buildStaged(text: seg.text, replyTo: validQuote(seg.quoteId)),
          );
        }
      }
      final ownerIdx = current.lastIndexWhere(
        (m) => m.isUser && m.replyTurnId == activeTurn.id,
      );
      if (reaction.isNotEmpty && ownerIdx >= 0) {
        if (staged.isEmpty) {
          current[ownerIdx] = current[ownerIdx].copyWith(
            reactionEmoji: reaction,
          );
        } else {
          staged[0] = staged[0].copyWith(reactionEmoji: reaction);
        }
      }
      if (isFollowup) {
        activeTurn.pendingBubbles = staged;
        activeTurn.inboxEventId = event.eventId;
        activeTurn.stagedFromInbox = true;
        _signalDetachedResult(activeTurn.detachedJobId!);
        return (changed: false, shouldAck: false, conversationId: null);
      }
      if (ownerIdx >= 0) {
        current.insertAll(ownerIdx + 1, staged);
      } else {
        current.addAll(staged);
      }
      _messagesByConversation[convId] = List<LunaChatMessage>.unmodifiable(
        current,
      );
      activeTurn.stagedFromInbox = true;
      _signalDetachedResult(activeTurn.detachedJobId!);
      return (changed: true, shouldAck: true, conversationId: convId);
    }

    // Immediate non-deferred merge (proactive, quick_reply, or background-completed).
    int ownerIdx = -1;
    if (replyTurnId != null && replyTurnId.isNotEmpty) {
      for (int i = 0; i < current.length; i++) {
        final m = current[i];
        if (m.isUser &&
            (m.replyTurnId == replyTurnId || m.replyGroupId == replyTurnId)) {
          current[i] = m.copyWith(
            completeReply: true,
            replyGroupId: replyTurnId,
          );
          ownerIdx = i;
        }
      }
    } else if (quickReplyUserId != null) {
      ownerIdx = current.lastIndexWhere((m) => m.id == quickReplyUserId);
    }

    if (reaction.isNotEmpty && ownerIdx >= 0) {
      current[ownerIdx] = current[ownerIdx].copyWith(reactionEmoji: reaction);
    }

    int offsetMs = 0;
    LunaChatMessage buildDelivered({
      String text = '',
      LunaPickedPhoto? photo,
      String? replyTo,
      ({String text, int atMs})? recall,
    }) {
      final ts = baseSentMs + offsetMs++;
      return LunaChatMessage(
        id: 'msg_${++_messageSeq}',
        sender: LunaMessageSender.ai,
        text: text,
        photos: photo == null ? const [] : [photo],
        sentAtMs: ts,
        sentAtOffsetMinutes: event.localOffsetMinutes,
        localDate: localDate,
        replyToMessageId: replyTo,
        recall: recall,
        replyGroupId: groupId,
      );
    }

    final delivered = <LunaChatMessage>[];
    for (final (i, seg) in preSegments.indexed) {
      if (recall != null && i == recall.precedingSegments) {
        delivered.add(
          buildDelivered(
            recall: (text: recall.draft, atMs: baseSentMs + offsetMs),
          ),
        );
      }
      delivered.add(
        buildDelivered(text: seg.text, replyTo: validQuote(seg.quoteId)),
      );
    }
    if (photo != null) {
      delivered.add(
        buildDelivered(photo: photo, replyTo: validQuote(quoteIds[null])),
      );
      for (final seg in postSegments) {
        delivered.add(
          buildDelivered(text: seg.text, replyTo: validQuote(seg.quoteId)),
        );
      }
    }

    if (isFollowup) {
      var shown = 0;
      for (var i = 0; i < current.length; i++) {
        final message = current[i];
        if (!message.isUser && message.replyGroupId == groupId) {
          shown++;
          if (message.replyTurnId != null) {
            current[i] = message.copyWith(completeReply: true);
          }
        }
      }
      delivered.removeRange(0, math.min(shown, delivered.length));
    }
    if (ownerIdx >= 0 && replyTurnId != null && replyTurnId.isNotEmpty) {
      current.insertAll(ownerIdx + 1, delivered);
    } else {
      current.addAll(delivered);
    }

    _messagesByConversation[convId] = List<LunaChatMessage>.unmodifiable(
      current,
    );

    // Mark unread if the user isn't actively viewing this role's chat.
    if (event.silentCompletion != true &&
        (_openCardId != event.cardId || _chatPaused)) {
      _setUnread(convId, true);
    }

    if (matchesActiveDetachedTurn) {
      activeTurn.completedDirectlyFromInbox = true;
      _signalDetachedResult(activeTurn.detachedJobId!);
    }
    if (event.cardId == _openCardId) unawaited(_refreshLiveState(event.cardId));

    return (changed: true, shouldAck: true, conversationId: convId);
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
