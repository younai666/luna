part of '../services/luna_group_chats.dart';

/// Foreground-process delivery owned by LunaChatEngine through LunaGroupChats.
/// Routes only report visibility and edits. SQLite remains the message authority.
class _LunaGroupDispatch {
  _LunaGroupDispatch(this._chats);

  static const _mergeWindowMs = 2200;
  static const _editExtensionMs = 1500;
  static const _mergeLimitMs = 6500;
  static const _imageBudget = 16 * 1024 * 1024;

  final LunaGroupChats _chats;
  final _sessions = <String, _GroupSession>{};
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
    final typing = _sessions[id]?.turn?.typing.entries
        .where((entry) => entry.value.visible)
        .map((entry) => entry.key)
        .toList();
    if (typing == null || typing.isEmpty) return null;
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
    final turn = _GroupTurn(
      groupId: id,
      epoch: ++session.turnEpoch,
      firstSendAt: merging ? previous.firstSendAt : _now(),
      batch: merging ? [...previous.batch] : [],
      reconcile:
          (previous?.writesInFlight ?? 0) > 0 || previous?.reconcile == true,
    );
    // Invalidate before stopping typing or waking an awaited delivery timer.
    session.turn = turn;
    previous?.cancel();
    if (previous != null) _chats._emit();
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
      if (!current(turn) || late == null || turn.attempted.contains(lateId)) {
        return;
      }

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

  Future<List<ChatImageInput>> _encodePhotos(_GroupTurn turn) async {
    final photos = <ChatImageInput>[];
    var remaining = _imageBudget;
    for (final message in turn.batch) {
      final sticker = message.sticker;
      final media = [
        for (final photo in message.photos) (photo, false),
        if (sticker != null && (sticker.description?.trim().isEmpty ?? true))
          (sticker.firstFrame, true),
      ];
      for (final (photo, isSticker) in media) {
        final encoded = await LunaPhotoPicker.encodePhotoForVision(photo);
        if (!current(turn)) return const [];
        if (encoded == null || encoded.encodedLength > remaining) continue;
        remaining -= encoded.encodedLength;
        photos.add(
          ChatImageInput(
            mimeType: encoded.mimeType,
            base64Data: encoded.base64Data,
            isSticker: isSticker,
          ),
        );
      }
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
      if (!current(turn) || prepared.status == GroupReplyStatus.superseded) {
        return;
      }
      if (prepared.status == GroupReplyStatus.failed ||
          prepared.status == GroupReplyStatus.waiting) {
        LunaDiagnostics.record(LunaEvent.chatFailed);
        return;
      }
      if (prepared.completed) return;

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
      final attention = prepared.attention;
      final ready =
          userSentAt +
          replyReadingMs(
            attention: attention,
            characters: characters,
            photos: attachments,
          ).toInt();
      final staggered = compact || turn.lastLandedAt == null
          ? 0
          : turn.lastLandedAt! + _staggerMs(attention);
      final timings = planReplyDelivery(
        bubbles: [
          for (final message in messages.skip(startIndex))
            ReplyDeliveryBubble(
              text: message.content,
              recalled: message.recalled,
            ),
        ],
        attention: attention,
        rhythm: prepared.rhythm,
        readyToTypeMs: PlatformInt64Util.from(ready),
        resultReadyMs: PlatformInt64Util.from(_now()),
        notBeforeMs: PlatformInt64Util.from(
          max(staggered, speaker.notBeforeMs.toInt()),
        ),
        creditRequestTime: true,
      );

      var imageDelay = 0;
      for (final (i, planned) in timings.indexed) {
        final index = startIndex + i;
        final row = messages[index];
        final timing = imageDelay == 0
            ? planned
            : _shiftTiming(planned, imageDelay);
        final deliverAt = timing.deliverAtMs.toInt();
        final image = prepared.image;
        if (image != null && image.messageIndex == index) {
          typing.stop();
          final photo = await _generateImage(turn, row, card, image, photos);
          if (!current(turn)) return;
          await _waitUntil(turn, deliverAt);
          if (!current(turn)) return;
          final delivered = await _deliver(
            turn,
            plan.turnId,
            card,
            index,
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
        if (!current(turn)) return;
        if (!await _deliver(turn, plan.turnId, card, index, compact: compact)) {
          return;
        }
        if (!current(turn)) return;
      }
      if (prepared.pendingReaction case final reaction?) {
        _scheduleReaction(turn, plan.turnId, reaction);
      }
    } catch (_) {
      if (current(turn)) LunaDiagnostics.record(LunaEvent.chatFailed);
    } finally {
      typing.stop();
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
      _showImageFailure(turn, '找不到用于改图的参考图片');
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
    if (!current(turn) || result == null) return null;
    if (!result.ok) {
      LunaDiagnostics.record(
        LunaEvent.imageFailed,
        statusCode: result.statusCode,
        latencyMs: result.latencyMs,
      );
      _showImageFailure(turn, '生成图片失败');
      return null;
    }
    final saved = await LunaPhotoPicker.saveGeneratedMedia(
      base64Data: result.base64Data,
      mimeType: result.mimeType,
      isSpriteSheetForGif: result.isSpriteSheetForGif,
    );
    if (current(turn)) {
      if (saved == null) {
        LunaDiagnostics.record(LunaEvent.imageFailed);
        _showImageFailure(turn, '无法处理生成的图片');
      } else {
        LunaDiagnostics.record(LunaEvent.imageReady);
      }
    }
    return saved;
  }

  void _showImageFailure(_GroupTurn turn, String message) {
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
    final encoded = await LunaPhotoPicker.encodePhotoForVision(photo);
    return encoded == null
        ? null
        : ChatImageInput(
            mimeType: encoded.mimeType,
            base64Data: encoded.base64Data,
          );
  }

  int _staggerMs(ReplyAttention attention) {
    final normal =
        sqrt(-2 * log(1 - _random.nextDouble())) *
        cos(2 * pi * _random.nextDouble());
    final pace = switch (attention) {
      ReplyAttention.engaged => .87,
      ReplyAttention.regular => 1.0,
      ReplyAttention.busy => 1.32,
      ReplyAttention.drowsy => 1.45,
      ReplyAttention.reflective => 1.12,
    };
    return (2100 * pace * exp(normal * .32)).round().clamp(1200, 5500);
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
    ({String messageId, LunaPickedPhoto photo})? image,
  }) async {
    final queued = turn.delivery;
    final released = Completer<void>();
    turn.delivery = released.future;
    try {
      await queued;
      if (!current(turn)) return false;
      if (turn.lastLandedAt case final last? when turn.lastLandedCard != card) {
        final gap = compact && turn.lastLandedCompact
            ? 450 + _random.nextInt(401)
            : 1200;
        await _waitUntil(turn, last + gap);
      }
      if (!current(turn)) return false;
      return await _commitBubble(
        turn,
        turnId,
        card,
        index,
        compact,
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
    ({String messageId, LunaPickedPhoto photo})? image,
  }) async {
    final result = await _writeRequest(
      turn,
      (request) => LunaGroupBridge.deliverReply(
        groupId: turn.groupId,
        turnId: turnId,
        cardId: card,
        messageIndex: index,
        requestId: request,
        image: image,
      ),
      (delivered) {
        if (delivered.reply.reactionMessage case final row?) {
          _publish(turn, row);
        }
        for (final row in delivered.reply.messages) {
          _publish(turn, row, photos: delivered.photos);
          if (row.content.isNotEmpty && !row.recalled) {
            turn.mentionSources.add(card);
          }
          turn.lastLandedAt = _now();
          turn.lastLandedCard = card;
          turn.lastLandedCompact = compact;
        }
        for (final reaction in delivered.reply.observerReactions) {
          _scheduleReaction(turn, turnId, reaction, observing: true);
        }
      },
    );
    if (!current(turn)) return false;
    if (result.archiveFailed) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      _showImageFailure(turn, '无法保存到群聊');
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
  }) {
    final existing = _chats
        .messagesFor(turn.groupId)
        .where((message) => message.id == row.messageId)
        .firstOrNull;
    final next = LunaGroupBridge.toChatMessage(
      row,
      localPhotos: existing?.photos ?? photos,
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
    ValueChanged<T> publish,
  ) async {
    turn.writesInFlight++;
    try {
      final result = await _request(turn, run);
      if (current(turn)) publish(result);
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
    if (session.turn case final turn?) _finish(turn);
  }

  void forget(String id) => _sessions.remove(id);

  void dispose() {
    for (final session in _sessions.values) {
      session.turn?.cancel();
    }
    _sessions.clear();
  }
}

class _GroupSession {
  int turnEpoch = 0;
  _GroupTurn? turn;
}

class _GroupTurn {
  _GroupTurn({
    required this.groupId,
    required this.epoch,
    required this.firstSendAt,
    required this.batch,
    required this.reconcile,
  });

  final String groupId;
  final int epoch;
  final int firstSendAt;
  List<LunaChatMessage> batch;
  bool reconcile;
  bool started = false;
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

  void cancel() {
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
    for (final rhythm in typing.values) {
      rhythm.stop();
    }
  }
}
