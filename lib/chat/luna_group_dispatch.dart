part of '../services/luna_group_chats.dart';

/// Foreground-process delivery owned by LunaChatEngine through LunaGroupChats.
/// Routes only report visibility and edits. SQLite remains the message authority.
class _LunaGroupDispatch {
  _LunaGroupDispatch(this._chats);

  static const _mergeWindowMs = 2200;
  static const _editExtensionMs = 1500;
  static const _mergeLimitMs = 6500;
  static const _imageBudget = 16 * 1024 * 1024;
  static const _encodedPhotoCacheBudget = 8 * 1024 * 1024;

  final LunaGroupChats _chats;
  final _sessions = <String, _GroupSession>{};
  final _encodedPhotoCache = <String, LunaEncodedPhoto>{};
  int _encodedPhotoCacheBytes = 0;
  final _random = Random();
  bool _foreground = true;

  static int _now() => clock.now().millisecondsSinceEpoch;

  int epochFor(String id) => _sessions[id]?.turnEpoch ?? 0;
  bool isActive(String id) => _sessions[id]?.turn != null;
  bool current(_GroupTurn turn) =>
      !_chats._disposed &&
      _sessions[turn.groupId]?.turnEpoch == turn.epoch &&
      identical(_sessions[turn.groupId]?.turn, turn);

  String? typingText(String id) {
    final session = _sessions[id];
    final typing = <String>{
      ...?session?.draining?.typing.entries
          .where((entry) => entry.value.visible)
          .map((entry) => entry.key),
      ...?session?.turn?.typing.entries
          .where((entry) => entry.value.visible)
          .map((entry) => entry.key),
    }.toList();
    if (typing.isEmpty) return null;
    final name =
        _chats
            .detailsFor(id)
            ?.members
            .where((member) => member.cardId == typing.first)
            .firstOrNull
            ?.nickname ??
        '群友';
    return typing.length == 1 ? '$name 正在输入' : '$name等${typing.length}人正在输入';
  }

  _GroupTurn begin(String id, {bool mergeUser = true}) {
    final session = _sessions.putIfAbsent(id, _GroupSession.new);
    final previous = session.turn;
    final merging =
        mergeUser &&
        previous != null &&
        !previous.started &&
        previous.batch.lastOrNull?.isSystemEvent != true;
    final imminent =
        !merging && mergeUser && previous != null && previous.started
        ? <String>{
            for (final entry in previous.typing.entries)
              if (entry.value.bubbleImminent) entry.key,
          }
        : const <String>{};
    final interruptedMidWave = merging
        ? previous.interruptedMidWave
        : (mergeUser &&
              previous != null &&
              previous.started &&
              !previous.idleFollowupWait);
    final turn = _GroupTurn(
      groupId: id,
      epoch: ++session.turnEpoch,
      firstSendAt: merging ? previous.firstSendAt : _now(),
      batch: merging ? [...previous.batch] : [],
      reconcile:
          (previous?.writesInFlight ?? 0) > 0 || previous?.reconcile == true,
      interruptedMidWave: interruptedMidWave,
    );
    // Invalidate before stopping typing or waking an awaited delivery timer.
    session.turn = turn;
    if (previous != null) {
      if (imminent.isNotEmpty) {
        session.draining?.cancel();
        session.draining = previous;
        previous.gracefullyInterrupt(imminent);
      } else {
        if (!merging) {
          session.draining?.cancel();
          session.draining = null;
        }
        previous.cancel();
      }
      _chats._emit();
    }
    return turn;
  }

  void accept(_GroupTurn turn, LunaChatMessage message) {
    turn.batch.add(message);
    _armMerge(turn, _now() + (message.isSystemEvent ? 620 : _mergeWindowMs));
  }

  void reject(_GroupTurn turn) {
    if (!current(turn)) return;
    if (turn.batch.isEmpty) {
      _finish(turn);
    } else {
      _armMerge(turn, _now() + _mergeWindowMs);
    }
  }

  void extendMergeWindow(String id) {
    final turn = _sessions[id]?.turn;
    if (turn == null ||
        turn.mergeTimer == null ||
        turn.batch.lastOrNull?.isSystemEvent == true) {
      return;
    }
    final next = min(
      turn.firstSendAt + _mergeLimitMs,
      _now() + _editExtensionMs,
    );
    if (next > turn.mergeDue) _armMerge(turn, next);
  }

  void _armMerge(_GroupTurn turn, int due) {
    turn.mergeDue = min(due, turn.firstSendAt + _mergeLimitMs);
    turn.mergeTimer?.cancel();
    turn.mergeTimer = Timer(
      Duration(milliseconds: max(0, turn.mergeDue - _now())),
      () {
        if (!current(turn)) return;
        turn.mergeTimer = null;
        turn.started = true;
        unawaited(_run(turn));
      },
    );
  }

  Future<void> resume(String id, List<LunaChatMessage> history) async {
    if (history.isEmpty || isActive(id)) return;
    final epoch = epochFor(id);
    final pending = await LunaGroupBridge.loadPendingTrigger(id);
    if (pending == null ||
        _chats._disposed ||
        _chats._openGroup != id ||
        _chats._resetting.contains(id) ||
        !_chats.isReady(id) ||
        epochFor(id) != epoch) {
      return;
    }
    final currentHistory = _chats.messagesFor(id);
    final turn = begin(id)..started = true;
    turn.batch.add(
      currentHistory
              .where((message) => message.id == pending.messageId)
              .firstOrNull ??
          LunaGroupBridge.toChatMessage(pending),
    );
    await _run(turn, history: currentHistory);
  }

  Future<void> _run(_GroupTurn turn, {List<LunaChatMessage>? history}) async {
    final id = turn.groupId;
    try {
      if (turn.reconcile) {
        await _reconcile(turn);
        if (!current(turn)) return;
      }
      var plan = history == null
          ? null
          : await LunaGroupBridge.loadActivePlan(id);
      if (!current(turn)) return;
      if (plan == null) {
        final scheduled = await _writeRequest(
          turn,
          (request) => LunaGroupBridge.scheduleTurn(
            id,
            userMessageId: turn.batch.last.id,
            mergedUserMessageIds: [
              for (final user in turn.batch.take(turn.batch.length - 1))
                user.id,
            ],
            interruptedMidWave: turn.interruptedMidWave,
            requestId: request,
          ),
          (scheduled) => _publish(turn, scheduled.userMessage),
        );
        if (!current(turn)) return;
        plan = scheduled.plan;
      } else if (history != null) {
        final batchIds = {...?plan.mergedUserMessageIds, plan.userMessageId};
        turn.batch = [
          for (final message in history)
            if (batchIds.contains(message.id)) message,
        ];
      }

      for (final reaction in plan.reactions) {
        _scheduleReaction(turn, plan.turnId, reaction);
      }
      final lateId = plan.lateLurker;
      final normal = plan.speakers
          .where((speaker) => speaker.cardId != lateId)
          .toList();
      final late = plan.speakers
          .where((speaker) => speaker.cardId == lateId)
          .firstOrNull;
      if (normal.isNotEmpty) await _runWave(turn, plan, normal);
      if (!current(turn)) return;
      if (late != null && !turn.attempted.contains(lateId)) {
        _chats._observeMemory(id, flush: _chats._openGroup != id);
        await _saveSnapshot(turn);
        if (!current(turn)) return;
        turn.lateDue = max(
          _now() + 12000 + _random.nextInt(23001),
          late.notBeforeMs.toInt(),
        );
        final gate = turn.lateGate = Completer<void>();
        _armLate(turn);
        await gate.future;
        if (!current(turn)) return;
        await _runWave(turn, plan, [late], softStart: true);
        if (!current(turn)) return;
      }
      if (turn.followupCard case final followupCard?) {
        turn.idleFollowupWait = true;
        final delayMs = 5000 + _random.nextInt(3001);
        await _waitUntil(turn, _now() + delayMs);
        turn.idleFollowupWait = false;
        if (!current(turn)) return;
        await _runFollowup(turn, plan, followupCard);
      }
    } catch (_) {
      if (current(turn)) LunaDiagnostics.record(LunaEvent.chatFailed);
    } finally {
      await Future.wait(turn.reactions);
      if (current(turn)) {
        if (turn.reconcile) {
          await _reconcile(turn);
        } else {
          await _saveSnapshot(turn);
        }
        if (current(turn)) {
          _finish(turn);
          _chats._observeMemory(id, flush: _chats._openGroup != id);
        }
      }
    }
  }

  Future<void> _runWave(
    _GroupTurn turn,
    GroupTurnPlanDto plan,
    List<GroupSpeakerPlanDto> speakers, {
    bool softStart = false,
  }) async {
    final photos = await _encodePhotos(turn);
    if (!current(turn)) return;
    final characters = turn.batch.fold(
      0,
      (count, user) => count + user.text.runes.length,
    );
    final attachments = turn.batch.fold(
      0,
      (count, user) => count + user.visualAttachmentCount,
    );
    final upcoming = [...speakers];
    final running = <String, Future<String>>{};
    void start(GroupSpeakerPlanDto speaker) {
      final card = speaker.cardId;
      upcoming.remove(speaker);
      turn.attempted.add(card);
      final follower = upcoming
          .where((slot) => slot.afterCardId == card)
          .firstOrNull;
      running[card] = _reply(
        turn,
        plan,
        speaker,
        follower,
        photos,
        characters,
        attachments,
        softStart,
      ).then((_) => card);
    }

    for (final speaker in speakers) {
      if (speaker.wave == GroupReplyWave.first && speaker.afterCardId == null) {
        start(speaker);
      }
    }
    String? following;
    while (current(turn) && (upcoming.isNotEmpty || running.isNotEmpty)) {
      if (following == null) {
        final ready = upcoming.where((speaker) {
          if (speaker.wave == GroupReplyWave.later) {
            return running.isEmpty && identical(upcoming.first, speaker);
          }
          // A peer can answer as soon as their own cue has landed, even
          // while an unrelated first-wave role is generating a photo.
          final after = speaker.afterCardId;
          return !running.containsKey(after) &&
              !upcoming.any((slot) => slot.cardId == after);
        }).firstOrNull;
        if (ready != null) {
          following = ready.cardId;
          start(ready);
        }
      }
      if (running.isEmpty) break;
      final speaker = await Future.any(running.values);
      running.remove(speaker);
      if (following == speaker) following = null;
      if (!current(turn)) break;
      if (!turn.mentionSources.remove(speaker)) continue;
      try {
        final next = await _request(
          turn,
          (request) => LunaGroupBridge.nextMentionSpeaker(
            turn.groupId,
            plan.turnId,
            speaker,
            requestId: request,
          ),
        );
        if (!current(turn)) break;
        if (next != null && !turn.attempted.contains(next.cardId)) {
          upcoming.removeWhere((slot) => slot.cardId == next.cardId);
          upcoming.insert(0, next);
        }
      } catch (_) {
        if (current(turn)) LunaDiagnostics.record(LunaEvent.chatFailed);
      }
    }
    await Future.wait(running.values);
  }

  Future<LunaEncodedPhoto?> _encodePhotoCached(LunaPickedPhoto photo) async {
    final key = photo.path;
    final cached = _encodedPhotoCache.remove(key);
    if (cached != null) {
      _encodedPhotoCache[key] = cached;
      return cached;
    }
    final encoded = await LunaPhotoPicker.encodePhotoForVision(
      photo,
      preferFile: true,
    );
    if (encoded == null || _chats._disposed) return encoded;
    final size = encoded.encodedLength;
    if (size <= _encodedPhotoCacheBudget) {
      final existing = _encodedPhotoCache.remove(key);
      if (existing != null) _encodedPhotoCacheBytes -= existing.encodedLength;
      while (_encodedPhotoCacheBytes + size > _encodedPhotoCacheBudget &&
          _encodedPhotoCache.isNotEmpty) {
        final oldestKey = _encodedPhotoCache.keys.first;
        _encodedPhotoCacheBytes -=
            _encodedPhotoCache.remove(oldestKey)!.encodedLength;
      }
      _encodedPhotoCache[key] = encoded;
      _encodedPhotoCacheBytes += size;
    }
    return encoded;
  }

  Future<List<ChatImageInput>> _encodePhotos(_GroupTurn turn) async {
    final candidates =
        <({LunaPickedPhoto photo, bool isSticker, String sourceMessageId})>[];
    final batchIds = {for (final message in turn.batch) message.id};
    for (final message in turn.batch) {
      if (candidates.length >= 6) break;
      final sticker = message.sticker;
      for (final photo in message.photos) {
        if (candidates.length >= 6) break;
        candidates.add((
          photo: photo,
          isSticker: false,
          sourceMessageId: message.id,
        ));
      }
      if (candidates.length < 6 &&
          sticker != null &&
          (sticker.description?.trim().isEmpty ?? true)) {
        candidates.add((
          photo: sticker.firstFrame,
          isSticker: true,
          sourceMessageId: message.id,
        ));
      }
    }

    // Retain short-window (recent 1–2 turns) and quoted photo multimodal vision
    // so peers do not go blind immediately on the next follow-up turn.
    final history = _chats.messagesFor(turn.groupId);
    final quoteIds = {
      for (final message in turn.batch) ?message.replyToMessageId,
    };
    final addedMessageIds = <String>{};
    for (final id in quoteIds) {
      if (candidates.length >= 6) break;
      final quoted = history
          .where((m) => m.id == id && !m.isRecalled && m.hasPhotos)
          .firstOrNull;
      if (quoted != null &&
          !batchIds.contains(quoted.id) &&
          addedMessageIds.add(quoted.id)) {
        for (final photo in quoted.photos) {
          if (candidates.length >= 6) break;
          candidates.add((
            photo: photo,
            isSticker: false,
            sourceMessageId: quoted.id,
          ));
        }
      }
    }
    var priorUserTurns = 0;
    var inUserSpan = false;
    for (final message in history.reversed) {
      if (candidates.length >= 6) break;
      if (batchIds.contains(message.id) || message.isRecalled) continue;
      if (message.isUser) {
        if (!inUserSpan) {
          priorUserTurns++;
          if (priorUserTurns > 2) break;
          inUserSpan = true;
        }
      } else {
        inUserSpan = false;
      }
      if (!message.hasPhotos || !addedMessageIds.add(message.id)) continue;
      for (final photo in message.photos) {
        if (candidates.length >= 6) break;
        candidates.add((
          photo: photo,
          isSticker: false,
          sourceMessageId: message.id,
        ));
      }
    }
    if (candidates.isEmpty) return const [];

    // Encode cache misses concurrently while preserving exact candidate order.
    final encodedList = await Future.wait([
      for (final candidate in candidates) _encodePhotoCached(candidate.photo),
    ]);
    if (!current(turn)) return const [];

    final photos = <ChatImageInput>[];
    var remaining = _imageBudget;
    for (var i = 0; i < candidates.length; i++) {
      final encoded = encodedList[i];
      if (encoded == null || encoded.encodedLength > remaining) continue;
      remaining -= encoded.encodedLength;
      photos.add(
        ChatImageInput(
          mimeType: encoded.mimeType,
          base64Data: encoded.base64Data,
          filePath: encoded.filePath,
          isSticker: candidates[i].isSticker,
          sourceMessageId: candidates[i].sourceMessageId,
        ),
      );
    }
    return photos;
  }

  Future<void> _reply(
    _GroupTurn turn,
    GroupTurnPlanDto plan,
    GroupSpeakerPlanDto speaker,
    GroupSpeakerPlanDto? next,
    List<ChatImageInput> photos,
    int characters,
    int attachments,
    bool softStart,
  ) async {
    final card = speaker.cardId;
    final typing = _typingFor(turn, card);
    final groupId = turn.groupId;
    try {
      final starting = _now();
      final userSentAt = turn.batch.last.sentAtMs ?? starting;
      if (!softStart && !speaker.brief && !typing.visible) {
        final ready =
            userSentAt +
            replyReadingMs(
              attention: ReplyAttention.regular,
              characters: characters,
              photos: attachments,
            ).toInt();
        typing.beginReading(max(ready, speaker.notBeforeMs.toInt() - 1400));
      }
      final prepared = await _request(
        turn,
        (request) => LunaGroupBridge.prepareReply(
          groupId: groupId,
          turnId: plan.turnId,
          cardId: card,
          currentPhotos: photos,
          requestId: request,
        ),
      );
      if (!_isPreparedDeliverable(turn, prepared)) return;

      final messages = prepared.messages;
      final startIndex = prepared.nextMessageIndex;
      if (messages.isEmpty) {
        final landed = await _deliver(turn, plan.turnId, card, startIndex);
        if (landed && prepared.pendingReaction != null) {
          _scheduleReaction(turn, plan.turnId, prepared.pendingReaction!);
        }
        return;
      }

      final compact =
          plan.hot &&
          speaker.wave == GroupReplyWave.first &&
          speaker.afterCardId == null &&
          messages.every(
            (message) =>
                !message.recalled &&
                message.photoCount == 0 &&
                message.sticker == null,
          ) &&
          messages.fold<int>(
                0,
                (length, message) => length + message.content.runes.length,
              ) <=
              24;
      final peer = speaker.afterCardId != null;
      final readFrom = peer ? starting : userSentAt;
      final ready =
          readFrom +
          replyReadingMs(
            attention: prepared.attention,
            characters: peer ? 0 : characters,
            photos: peer ? 0 : attachments,
          ).toInt();
      await _deliverPrepared(
        turn,
        turnId: plan.turnId,
        card: card,
        prepared: prepared,
        photos: photos,
        next: next,
        compact: compact,
        peer: peer,
        brief: speaker.brief,
        readyMs: ready,
        notBeforeMs: speaker.notBeforeMs.toInt(),
        allowFollowup: true,
      );
    } catch (_) {
      if (current(turn)) LunaDiagnostics.record(LunaEvent.chatFailed);
    } finally {
      typing.stop();
      if (turn.completeDraining(card, _sessions[groupId])) {
        _chats._emit();
      }
    }
  }

  Future<void> _runFollowup(
    _GroupTurn turn,
    GroupTurnPlanDto plan,
    String card,
  ) async {
    final typing = _typingFor(turn, card);
    final groupId = turn.groupId;
    try {
      final prepared = await _request(
        turn,
        (request) => LunaGroupBridge.prepareFollowupReply(
          groupId: groupId,
          turnId: plan.turnId,
          cardId: card,
          requestId: request,
        ),
      );
      if (!_isPreparedDeliverable(turn, prepared)) return;

      final followupTurnId = '${plan.turnId}:followup';
      if (prepared.messages.isEmpty) {
        await _deliver(turn, followupTurnId, card, prepared.nextMessageIndex);
        return;
      }
      final photos = prepared.image == null
          ? const <ChatImageInput>[]
          : await _encodePhotos(turn);
      if (!current(turn)) return;
      await _deliverPrepared(
        turn,
        turnId: followupTurnId,
        card: card,
        prepared: prepared,
        photos: photos,
        compact: false,
        readyMs: _now(),
        notBeforeMs: 0,
        allowFollowup: false,
      );
    } catch (_) {
      if (current(turn)) LunaDiagnostics.record(LunaEvent.chatFailed);
    } finally {
      typing.stop();
      if (turn.completeDraining(card, _sessions[groupId])) {
        _chats._emit();
      }
    }
  }

  bool _isPreparedDeliverable(_GroupTurn turn, GroupPreparedReplyDto prepared) {
    if (!current(turn) || prepared.status == GroupReplyStatus.superseded) {
      return false;
    }
    if (prepared.status == GroupReplyStatus.failed ||
        prepared.status == GroupReplyStatus.waiting) {
      LunaDiagnostics.record(LunaEvent.chatFailed);
      return false;
    }
    return !prepared.completed;
  }

  Future<void> _deliverPrepared(
    _GroupTurn turn, {
    required String turnId,
    required String card,
    required GroupPreparedReplyDto prepared,
    required List<ChatImageInput> photos,
    GroupSpeakerPlanDto? next,
    required bool compact,
    bool peer = false,
    bool brief = false,
    required int readyMs,
    required int notBeforeMs,
    required bool allowFollowup,
  }) async {
    final typing = _typingFor(turn, card);
    final messages = prepared.messages;
    final startIndex = prepared.nextMessageIndex;
    final timings = planReplyDelivery(
      bubbles: [
        for (final message in messages.skip(startIndex))
          ReplyDeliveryBubble(
            text: message.content,
            recalled: message.recalled,
          ),
      ],
      attention: prepared.attention,
      rhythm: prepared.rhythm,
      readyToTypeMs: PlatformInt64Util.from(readyMs),
      resultReadyMs: PlatformInt64Util.from(_now()),
      notBeforeMs: PlatformInt64Util.from(notBeforeMs),
      creditRequestTime: true,
    );

    var imageDelay = 0;
    for (final (i, planned) in timings.indexed) {
      final index = startIndex + i;
      final row = messages[index];
      final image = prepared.image;
      final isImageBubble = image != null && image.messageIndex == index;
      // Let synthesis overlap the normal reading delay. An interrupted turn
      // never writes a file unless the message itself is being committed.
      final voice =
          index == 0 &&
              prepared.voiceRequested == true &&
              row.content.isNotEmpty &&
              !isImageBubble
          ? LunaVoice.synthesize(card, row.content)
          : null;
      final gap = _landingGapMs(
        prepared.attention,
        row.content.runes.length,
        peer: peer,
        brief: brief,
      );
      final timing = imageDelay == 0
          ? planned
          : _shiftTiming(planned, imageDelay);
      final deliverAt = timing.deliverAtMs.toInt();
      if (isImageBubble) {
        typing.stop();
        final photo = await _generateImage(turn, row, card, image, photos);
        if (!current(turn)) return;
        await _waitUntil(turn, deliverAt);
        if (!current(turn)) return;
        final delivered = await _deliver(
          turn,
          turnId,
          card,
          index,
          gapMs: gap,
          image: photo == null
              ? null
              : (messageId: row.messageId, photo: photo),
        );
        if (!delivered) return;
        imageDelay = max(0, _now() - deliverAt);
        continue;
      }
      if (row.content.isEmpty && !row.recalled) {
        typing.stop();
        // A standalone sticker has no typing indicator of its own.
        await _waitUntil(turn, deliverAt);
      } else {
        if (next != null &&
            !next.brief &&
            next.afterCardId == card &&
            next.wave == GroupReplyWave.first &&
            i == timings.length - 1) {
          final start = max(_now() + 120, timing.typingAtMs.toInt() + 160);
          if (start < deliverAt) {
            _typingFor(turn, next.cardId).beginReading(start);
          }
        }
        await typing.waitForDelivery(timing);
      }
      final audio = voice == null ? null : await voice;
      if (current(turn) && voice != null && audio == null) {
        _showMediaFailure(turn, '语音合成失败，已保留原文');
      }
      final graceful = !current(turn) && turn.takeGraceful(card);
      if (!current(turn) && !graceful) return;
      if (!await _deliver(
        turn,
        turnId,
        card,
        index,
        voice: audio == null ? null : (messageId: row.messageId, bytes: audio),
        compact: compact,
        gapMs: gap,
        graceful: graceful,
      )) {
        return;
      }
      if (!current(turn)) return;
    }
    if (allowFollowup && prepared.followup) {
      turn.followupCard ??= card;
    }
    if (prepared.pendingReaction case final reaction?) {
      _scheduleReaction(turn, turnId, reaction);
    }
  }

  ReplyDeliveryTiming _shiftTiming(ReplyDeliveryTiming timing, int delta) {
    PlatformInt64 shift(PlatformInt64 value) =>
        PlatformInt64Util.from(value.toInt() + delta);
    PlatformInt64? shiftOptional(PlatformInt64? value) =>
        value == null ? null : shift(value);
    return ReplyDeliveryTiming(
      typingAtMs: shift(timing.typingAtMs),
      deliverAtMs: shift(timing.deliverAtMs),
      pauseAtMs: shiftOptional(timing.pauseAtMs),
      resumeAtMs: shiftOptional(timing.resumeAtMs),
      recallUntilMs: shiftOptional(timing.recallUntilMs),
    );
  }

  Future<LunaPickedPhoto?> _generateImage(
    _GroupTurn turn,
    GroupMessageDto row,
    String card,
    GroupReplyImageDto image,
    List<ChatImageInput> currentPhotos,
  ) async {
    final reference = image.directive.useImg2Img
        ? await _imageReference(turn, row, card, currentPhotos)
        : null;
    if (!current(turn)) return null;
    if (image.directive.useImg2Img && reference == null) {
      LunaDiagnostics.record(LunaEvent.imageFailed);
      _showMediaFailure(turn, '找不到用于改图的参考图片');
      return null;
    }
    final result = await _request(
      turn,
      (request) => LunaGroupBridge.generateImage(
        cardId: card,
        image: image,
        referenceImage: reference,
        requestId: request,
      ),
    );
    if (!current(turn) || result == null) {
      if (result?.savedPath case final path? when path.isNotEmpty) {
        unawaited(File(path).delete().then((_) {}, onError: (_) {}));
      }
      return null;
    }
    if (!result.ok) {
      LunaDiagnostics.record(
        LunaEvent.imageFailed,
        statusCode: result.statusCode,
        latencyMs: result.latencyMs,
      );
      _showMediaFailure(turn, '生成图片失败');
      return null;
    }
    final saved = await LunaPhotoPicker.saveGeneratedMedia(
      base64Data: result.base64Data,
      filePath: result.savedPath,
      mimeType: result.mimeType,
      isSpriteSheetForGif: result.isSpriteSheetForGif,
    );
    if (current(turn)) {
      if (saved == null) {
        LunaDiagnostics.record(LunaEvent.imageFailed);
        _showMediaFailure(turn, '无法处理生成的图片');
      } else {
        LunaDiagnostics.record(LunaEvent.imageReady);
      }
    }
    return saved;
  }

  void _showMediaFailure(_GroupTurn turn, String message) {
    if (_chats._visibleGroup == turn.groupId) {
      _chats._onImageFailure?.call(message);
    }
  }

  Future<ChatImageInput?> _imageReference(
    _GroupTurn turn,
    GroupMessageDto row,
    String card,
    List<ChatImageInput> currentPhotos,
  ) async {
    final history = _chats.messagesFor(turn.groupId);
    final quoteIds = [
      for (final message in turn.batch.reversed) ?message.replyToMessageId,
      ?row.replyToMessageId,
    ];
    final quoted = quoteIds
        .map((id) => history.where((message) => message.id == id).firstOrNull)
        .whereType<LunaChatMessage>()
        .where((message) => !message.isRecalled && message.hasPhotos)
        .firstOrNull;
    if (quoted == null) {
      final currentImage = currentPhotos
          .where((image) => image.isSticker != true)
          .lastOrNull;
      if (currentImage != null) return currentImage;
    }
    final recent = history.reversed
        .take(8)
        .where((message) => !message.isRecalled && message.hasPhotos)
        .firstOrNull;
    final avatar = LunaRustBridge.characterCard(card)?.avatarPath;
    final photo =
        (quoted ?? recent)?.photos.last ??
        switch (avatar) {
          final path? when path.isNotEmpty => LunaPickedPhoto(
            path: path,
            name: 'reference',
          ),
          _ => null,
        };
    if (photo == null) return null;
    final encoded = await LunaPhotoPicker.encodePhotoForVision(
      photo,
      preferFile: true,
    );
    return encoded == null
        ? null
        : ChatImageInput(
            mimeType: encoded.mimeType,
            base64Data: encoded.base64Data,
            filePath: encoded.filePath,
          );
  }

  int _landingGapMs(
    ReplyAttention attention,
    int characters, {
    required bool peer,
    required bool brief,
  }) {
    final base = peer ? 1200 : (brief ? 1450 : 1650);
    final energy = switch (attention) {
      ReplyAttention.engaged => 0,
      ReplyAttention.regular => 130,
      ReplyAttention.reflective => 250,
      ReplyAttention.busy => 400,
      ReplyAttention.drowsy => 600,
    };
    return base + energy + min(characters, 40) * 18 + _random.nextInt(401);
  }

  LunaTypingRhythm _typingFor(_GroupTurn turn, String card) =>
      turn.typing.putIfAbsent(
        card,
        () => LunaTypingRhythm(() {
          if (current(turn)) _chats._emit();
        }, nowMs: _now),
      );

  Future<bool> _deliver(
    _GroupTurn turn,
    String turnId,
    String card,
    int index, {
    bool compact = false,
    int gapMs = 0,
    bool graceful = false,
    ({String messageId, LunaPickedPhoto photo})? image,
    ({String messageId, Uint8List bytes})? voice,
  }) async {
    final queued = turn.delivery;
    final released = Completer<void>();
    turn.delivery = released.future;
    try {
      await queued;
      if (_chats._disposed || (!current(turn) && !graceful)) return false;
      if (!graceful &&
          turn.lastLandedAt != null &&
          turn.lastLandedCard != card) {
        final last = turn.lastLandedAt!;
        final gap = compact && turn.lastLandedCompact
            ? 450 + _random.nextInt(401)
            : gapMs;
        await _waitUntil(turn, last + gap);
      }
      if (_chats._disposed || (!current(turn) && !graceful)) return false;
      return await _commitBubble(
        turn,
        turnId,
        card,
        index,
        compact,
        graceful: graceful,
        voice: voice,
        image: image,
      );
    } finally {
      released.complete();
    }
  }

  Future<bool> _commitBubble(
    _GroupTurn turn,
    String turnId,
    String card,
    int index,
    bool compact, {
    bool graceful = false,
    ({String messageId, LunaPickedPhoto photo})? image,
    ({String messageId, Uint8List bytes})? voice,
  }) async {
    final result = await _writeRequest(
      turn,
      (request) => LunaGroupBridge.deliverReply(
        groupId: turn.groupId,
        turnId: turnId,
        cardId: card,
        messageIndex: index,
        requestId: request,
        graceful: graceful,
        voice: voice,
        image: image,
      ),
      (delivered) {
        if (delivered.reply.reactionMessage case final row?) {
          _publish(turn, row);
        }
        for (final row in delivered.reply.messages) {
          _publish(
            turn,
            row,
            photos: delivered.photos,
            voice: delivered.voicePath,
          );
          if (row.content.isNotEmpty && !row.recalled && !graceful) {
            turn.mentionSources.add(card);
          }
          turn.lastLandedAt = _now();
          turn.lastLandedCard = card;
          turn.lastLandedCompact = compact;
        }
        if (!graceful) {
          for (final reaction in delivered.reply.observerReactions) {
            _scheduleReaction(turn, turnId, reaction, observing: true);
          }
        }
      },
      graceful: graceful,
    );
    if (_chats._disposed || (!current(turn) && !graceful)) return false;
    if (result.archiveFailed) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      _showMediaFailure(turn, '无法保存到群聊');
      return false;
    }
    final delivered = result.reply;
    if (delivered.status == GroupReplyStatus.superseded) return false;
    if (delivered.status == GroupReplyStatus.failed ||
        delivered.status == GroupReplyStatus.waiting) {
      LunaDiagnostics.record(LunaEvent.chatFailed);
      return false;
    }
    return true;
  }

  void _scheduleReaction(
    _GroupTurn turn,
    String turnId,
    GroupReactionDto reaction, {
    bool observing = false,
  }) {
    if (!current(turn)) return;
    turn.reactions.add(() async {
      final delay = observing
          ? 3000 + _random.nextInt(5001)
          : 2000 + _random.nextInt(4001);
      await _waitUntil(turn, _now() + delay);
      if (!current(turn)) return;
      try {
        await _writeRequest(
          turn,
          (request) => LunaGroupBridge.applyReaction(
            groupId: turn.groupId,
            turnId: turnId,
            reaction: reaction,
            requestId: request,
          ),
          (row) {
            if (row != null) _publish(turn, row);
          },
        );
      } catch (_) {
        if (current(turn)) LunaDiagnostics.record(LunaEvent.chatFailed);
      }
    }());
  }

  void _publish(
    _GroupTurn turn,
    GroupMessageDto row, {
    List<LunaPickedPhoto> photos = const [],
    String? voice,
  }) {
    final existing = _chats
        .messagesFor(turn.groupId)
        .where((message) => message.id == row.messageId)
        .firstOrNull;
    final next = LunaGroupBridge.toChatMessage(
      row,
      localPhotos: existing?.photos ?? photos,
      voice: existing?.voicePath ?? voice,
    );
    // Multiple staggered reactions on the same bubble can return out of order.
    final reactions = existing?.groupReactions ?? const <String, String>{};
    _chats._publish(turn.groupId, row, [
      if (!next.isRecalled && reactions.isNotEmpty)
        next.copyWith(
          groupReactions: Map.unmodifiable({
            ...reactions,
            ...next.groupReactions,
          }),
        )
      else
        next,
    ]);
  }

  Future<T> _request<T>(_GroupTurn turn, Future<T> Function(int) run) async {
    final id = LunaRustBridge.beginRequest();
    if (id == null) throw StateError('群聊存储尚未就绪');
    turn.requests.add(id);
    try {
      return await run(id);
    } finally {
      LunaRustBridge.cancelRequest(id);
      turn.requests.remove(id);
    }
  }

  Future<T> _writeRequest<T>(
    _GroupTurn turn,
    Future<T> Function(int) run,
    ValueChanged<T> publish, {
    bool graceful = false,
  }) async {
    turn.writesInFlight++;
    try {
      final result = await _request(turn, run);
      if (current(turn) || (graceful && !_chats._disposed)) {
        publish(result);
      }
      return result;
    } catch (_) {
      turn.reconcile = true;
      rethrow;
    } finally {
      turn.writesInFlight--;
    }
  }

  Future<void> _waitUntil(_GroupTurn turn, int at) async {
    final remaining = at - _now();
    if (remaining <= 0) return;
    final gate = Completer<void>();
    final timer = Timer(Duration(milliseconds: remaining), gate.complete);
    turn.timers[timer] = gate;
    await gate.future;
    turn.timers.remove(timer);
  }

  void setForeground(bool foreground) {
    if (_foreground == foreground) return;
    _foreground = foreground;
    for (final session in _sessions.values) {
      if (session.turn case final turn?) _armLate(turn);
    }
  }

  void _armLate(_GroupTurn turn) {
    turn.lateTimer?.cancel();
    turn.lateTimer = null;
    final gate = turn.lateGate;
    if (!_foreground || gate == null || !current(turn)) return;
    turn.lateTimer = Timer(
      Duration(milliseconds: max(0, turn.lateDue - _now())),
      () {
        turn.lateGate = null;
        turn.lateTimer = null;
        gate.complete();
      },
    );
  }

  Future<void> _saveSnapshot(_GroupTurn turn) async {
    try {
      await LunaGroupBridge.saveSnapshot(
        turn.groupId,
        () => current(turn) ? _chats.messagesFor(turn.groupId) : null,
      );
    } catch (_) {
      if (current(turn)) LunaDiagnostics.record(LunaEvent.storageFailed);
    }
  }

  Future<void> _reconcile(_GroupTurn turn) async {
    try {
      final messages = await LunaGroupBridge.syncMessages(turn.groupId);
      if (!current(turn)) return;
      _chats._feeds[turn.groupId] = messages;
      turn.reconcile = false;
      _chats._emit();
    } catch (_) {
      if (current(turn)) LunaDiagnostics.record(LunaEvent.storageFailed);
    }
  }

  void _finish(_GroupTurn turn) {
    _sessions[turn.groupId]!.turn = null;
    turn.cancel();
    _chats._releaseFeed(turn.groupId);
    _chats._emit();
  }

  void interrupt(String id) {
    final session = _sessions.putIfAbsent(id, _GroupSession.new);
    session.turnEpoch++;
    session.draining?.cancel();
    session.draining = null;
    if (session.turn case final turn?) _finish(turn);
  }

  void forget(String id) => _sessions.remove(id);

  void dispose() {
    for (final session in _sessions.values) {
      session.draining?.cancel();
      session.turn?.cancel();
    }
    _sessions.clear();
    _encodedPhotoCache.clear();
    _encodedPhotoCacheBytes = 0;
  }
}

class _GroupSession {
  int turnEpoch = 0;
  _GroupTurn? turn;
  _GroupTurn? draining;
}

class _GroupTurn {
  _GroupTurn({
    required this.groupId,
    required this.epoch,
    required this.firstSendAt,
    required this.batch,
    required this.reconcile,
    this.interruptedMidWave = false,
  });

  final String groupId;
  final int epoch;
  final int firstSendAt;
  List<LunaChatMessage> batch;
  bool reconcile;
  final bool interruptedMidWave;
  bool started = false;
  bool idleFollowupWait = false;
  String? followupCard;
  final gracefulCards = <String>{};
  final drainingCards = <String>{};
  int? lastLandedAt;
  String? lastLandedCard;
  bool lastLandedCompact = false;
  Future<void> delivery = Future<void>.value();
  final requests = <int>{};
  int writesInFlight = 0;
  final attempted = <String>{};
  final mentionSources = <String>{};
  final timers = <Timer, Completer<void>>{};
  final reactions = <Future<void>>[];
  final typing = <String, LunaTypingRhythm>{};
  Timer? mergeTimer;
  int mergeDue = 0;
  Timer? lateTimer;
  Completer<void>? lateGate;
  int lateDue = 0;

  void gracefullyInterrupt(Set<String> imminentCards) {
    gracefulCards
      ..clear()
      ..addAll(imminentCards);
    drainingCards
      ..clear()
      ..addAll(imminentCards);
    _abortPending(keepTyping: imminentCards);
  }

  bool takeGraceful(String card) => gracefulCards.remove(card);

  bool completeDraining(String card, _GroupSession? session) {
    if (!drainingCards.remove(card)) return false;
    if (drainingCards.isEmpty && identical(session?.draining, this)) {
      session!.draining = null;
      return true;
    }
    return false;
  }

  void cancel() {
    gracefulCards.clear();
    drainingCards.clear();
    _abortPending();
  }

  void _abortPending({Set<String> keepTyping = const {}}) {
    for (final id in requests) {
      LunaRustBridge.cancelRequest(id);
    }
    for (final MapEntry(key: timer, value: gate) in timers.entries) {
      timer.cancel();
      if (!gate.isCompleted) gate.complete();
    }
    timers.clear();
    mergeTimer?.cancel();
    lateTimer?.cancel();
    lateGate?.complete();
    lateGate = null;
    for (final entry in typing.entries) {
      if (!keepTyping.contains(entry.key)) {
        entry.value.stop();
      }
    }
  }
}
