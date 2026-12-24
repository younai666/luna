part of '../luna_chat_engine.dart';

extension _LunaConversationMaintenance on LunaChatEngine {
  Future<void> _reconcileMemory(
    List<LunaConversationSummary> conversations,
  ) async {
    await LunaRustBridge.ensureInitialized();
    if (_disposed || !LunaRustBridge.hasMemoryStorage) return;
    try {
      await LunaRustBridge.reconcileStoredMemory([
        for (final conversation in conversations)
          if (!conversation.isGroup) conversation.id,
      ]);
    } catch (error) {
      LunaDiagnostics.recordMemoryHistoryFailure(error);
    }
  }

  Future<void> _backfillMemory(List<LunaConversationSummary> saved) async {
    await _memoryReconciliation;
    if (_disposed || !LunaRustBridge.hasMemoryStorage) return;
    if (_activeConversationId case final String activeId) {
      _scheduleMaintenance(activeId);
    }
    for (final conversation in saved) {
      if (_disposed) break;
      if (conversation.isGroup) continue;
      final id = conversation.id;
      final cardId = conversation.characterCardId;
      if (id == _activeConversationId ||
          cardId == null ||
          LunaRustBridge.characterCard(cardId) == null ||
          !_maintaining.add(id)) {
        continue;
      }
      try {
        await _indexMemoryHistory(id, cardId);
      } catch (error) {
        LunaDiagnostics.recordMemoryHistoryFailure(error);
      } finally {
        _maintaining.remove(id);
        if (_queuedMaintenance.containsKey(id)) _scheduleMaintenance(id);
      }
    }
    if (_disposed) return;
    for (final card in LunaRustBridge.personaLibrary.value.cards) {
      _scheduleReflection(card.id);
    }
  }

  void _scheduleMaintenance(String conversationId, {bool flushTail = false}) {
    if (_disposed || !LunaRustBridge.hasMemoryStorage) return;
    if (_conversation(conversationId)?.characterCardId
        case final String cardId) {
      _scheduleReflection(cardId);
    }
    _queuedMaintenance.update(
      conversationId,
      (queued) => queued || flushTail,
      ifAbsent: () => flushTail,
    );
    if (_maintaining.add(conversationId)) {
      runLunaDetached(
        _drainMaintenance(conversationId),
        LunaEvent.memoryObserveFailed,
      );
    }
  }

  Future<void> _drainMaintenance(String conversationId) async {
    try {
      await _memoryReconciliation;
      ({String cardId, int revision})? indexedForMore;
      while (!_disposed) {
        final flushTail = _queuedMaintenance.remove(conversationId);
        if (flushTail == null) break;
        final previous = indexedForMore;
        indexedForMore = null;
        final cardId = _conversation(conversationId)?.characterCardId;
        if (cardId == null) continue;
        final int? indexed;
        // Opening a stored conversation can replace the in-memory list while
        // keeping its rows unchanged. Reuse the index for that same revision.
        if (previous != null &&
            previous.cardId == cardId &&
            previous.revision == (_historyRevisions[conversationId] ?? 0)) {
          indexed = previous.revision;
        } else {
          if (!await LunaChatStorage.flushPending()) continue;
          try {
            indexed = await _indexMemoryHistory(conversationId, cardId);
          } catch (error) {
            LunaDiagnostics.recordMemoryHistoryFailure(error);
            continue;
          }
        }
        if (indexed == null ||
            _disposed ||
            _conversation(conversationId)?.characterCardId != cardId ||
            LunaRustBridge.characterCard(cardId) == null ||
            !LunaRustBridge.isLiveProviderReadyFor(cardId)) {
          continue;
        }
        final request = LunaRustBridge.beginMemoryRequest(cardId);
        if (request == null) continue;
        try {
          final result = await LunaRustBridge.observeMemory(
            conversationId: conversationId,
            cardId: cardId,
            requestId: request,
            flushTail: flushTail,
          );
          if (_disposed ||
              _conversation(conversationId)?.characterCardId != cardId ||
              LunaRustBridge.characterCard(cardId) == null) {
            continue;
          }
          if (result.committed) {
            _scheduleReflection(cardId, doNow: result.reflectionDue);
          }
          if (result.hasMore) {
            indexedForMore = (cardId: cardId, revision: indexed);
            _queuedMaintenance.update(
              conversationId,
              (queued) => queued || flushTail,
              ifAbsent: () => flushTail,
            );
          }
        } finally {
          LunaRustBridge.finishMemoryRequest(cardId, request);
        }
      }
    } finally {
      _maintaining.remove(conversationId);
      if (!_disposed && _queuedMaintenance.containsKey(conversationId)) {
        _scheduleMaintenance(conversationId);
      }
    }
  }

  Future<int?> _indexMemoryHistory(String conversationId, String cardId) async {
    final pending = _memoryIndexing[conversationId];
    if (pending != null) {
      final indexed = await pending;
      if (indexed == null ||
          indexed == (_historyRevisions[conversationId] ?? 0)) {
        return indexed;
      }
    }
    return _memoryIndexing.putIfAbsent(
      conversationId,
      () => _writeMemoryIndex(conversationId, cardId).whenComplete(() {
        _memoryIndexing.remove(conversationId);
      }),
    );
  }

  Future<void> _syncHistoryForMemoryRefresh(String cardId) async {
    await _historyReady;
    await _memoryReconciliation;
    try {
      if (_disposed || _historyLoadFailed) {
        throw StateError('聊天记录未就绪');
      }
      if (!await LunaChatStorage.flushPending()) {
        throw StateError('聊天记录尚未写入磁盘');
      }
      for (final conversation in _conversations.toList(growable: false)) {
        if (conversation.isGroup || conversation.characterCardId != cardId) {
          continue;
        }
        final indexed = await _indexMemoryHistory(conversation.id, cardId);
        if (indexed == null &&
            _conversation(conversation.id)?.characterCardId == cardId) {
          throw StateError('记忆索引检查点已变更');
        }
      }
    } catch (error) {
      LunaDiagnostics.recordMemoryHistoryFailure(error);
      rethrow;
    }
  }

  Future<int?> _writeMemoryIndex(String conversationId, String cardId) async {
    if (_conversation(conversationId) == null ||
        LunaRustBridge.characterCard(cardId) == null) {
      return null;
    }
    // Opening the same chat already owns a page read and quote resolution.
    if (_loadingHistories[conversationId] case final loading?) await loading;
    final cold = _messagesByConversation[conversationId] == null
        ? await LunaPrivateChatStorage.loadPage(
            conversationId,
            resolveQuotes: false,
          )
        : null;
    if (_disposed || _conversation(conversationId) == null) return null;
    final cached = _messagesByConversation[conversationId];
    final revision = _historyRevisions[conversationId] ?? 0;
    final history = cached ?? cold!.messages;
    var prefix = cached == null ? cold!.prefix : _prefixes[conversationId];
    var messages = LunaChatStorage.messagesForMemory(history);
    var checkpoint = await LunaRustBridge.conversationMemoryCheckpoint(
      conversationId: conversationId,
      cardId: cardId,
    );
    if (checkpoint == null) return null;
    // Checkpoints are absolute. A missing anchor outside the resident page is
    // not evidence of a reset. Read the prefix only for an actual backfill.
    if (prefix != null &&
        (checkpoint.timedCount < prefix.count ||
            !_matchesIndexedAnchor(checkpoint, messages, prefix) ||
            checkpoint.recalledCount >
                _recalledIds(messages, checkpoint, prefix).length)) {
      final older = await LunaPrivateChatStorage.loadMessages(
        conversationId,
        beforePosition: prefix.before,
      );
      messages = [...LunaChatStorage.messagesForMemory(older), ...messages];
      prefix = null;
    }
    final base = prefix?.count ?? 0;
    var reset = !_matchesIndexedAnchor(checkpoint, messages, prefix);
    if (!reset) {
      final recalled = _recalledIds(messages, checkpoint, prefix);
      checkpoint = await _syncIndexedRetractions(
        conversationId,
        cardId,
        checkpoint,
        recalled,
      );
      if (checkpoint == null) return null;
      reset = checkpoint.recalledCount != recalled.length;
      if (reset && prefix != null) return null;
    }
    var start = reset ? 0 : checkpoint.indexedCount - base;
    while (reset ||
        start < messages.length ||
        checkpoint!.timedCount < checkpoint.indexedCount) {
      if (_disposed ||
          _conversation(conversationId)?.characterCardId != cardId ||
          revision != (_historyRevisions[conversationId] ?? 0)) {
        return null;
      }
      final end = (start + 96).clamp(start, messages.length);
      final timed = checkpoint!.timedCount;
      final timedEnd = (timed + 128).clamp(timed, checkpoint.indexedCount);
      final next = await LunaRustBridge.syncMemoryHistory(
        MemoryHistorySyncDto(
          conversationId: conversationId,
          cardId: cardId,
          expectedCount: checkpoint.indexedCount,
          expectedLastId: checkpoint.lastMessageId,
          expectedHistoryVersion: checkpoint.historyVersion,
          reset: reset,
          expectedTimedCount: timed,
          localMinutes: [
            if (!reset)
              for (var index = timed; index < timedEnd; index++)
                _memoryLocalTime(messages[index - base]).minute,
          ],
          messages: [
            for (var index = start; index < end; index++)
              _memoryMessage(messages[index]),
          ],
        ),
      );
      if (next == null) return null;
      checkpoint = next;
      start = next.indexedCount - base;
      reset = false;
    }
    return revision;
  }

  MemoryHistoryMessageDto _memoryMessage(LunaChatMessage message) {
    final local = _memoryLocalTime(message);
    return MemoryHistoryMessageDto(
      id: message.id,
      isUser: message.isUser,
      content: message.isRecalled ? '' : message.text,
      images: message.visualAttachmentCount,
      recalled: message.isRecalled,
      sentAtMs: message.sentAtMs ?? 0,
      localDate: local.day,
      localMinute: local.minute,
      stickerSha256: message.isRecalled ? null : message.sticker?.contentHash,
      replyToMessageId: message.isRecalled ? null : message.replyToMessageId,
      callId: message.isRecalled || message.isCallRecord
          ? null
          : message.callId,
    );
  }

  ({String day, int? minute}) _memoryLocalTime(LunaChatMessage message) {
    final timestamp = message.sentAtMs;
    if (timestamp == null) return (day: message.localDate ?? '', minute: null);
    final offset = message.sentAtOffsetMinutes;
    final local = offset == null
        ? DateTime.fromMillisecondsSinceEpoch(timestamp)
        : DateTime.fromMillisecondsSinceEpoch(
            timestamp,
            isUtc: true,
          ).add(Duration(minutes: offset));
    final inferredDay = local.year >= 0 && local.year <= 9999
        ? local.toIso8601String().substring(0, 10)
        : '';
    final day = message.localDate ?? inferredDay;
    return (
      day: day,
      minute: day.isNotEmpty && day == inferredDay
          ? local.hour * 60 + local.minute
          : null,
    );
  }

  List<String> _recalledIds(
    List<LunaChatMessage> messages,
    MemoryCheckpointDto checkpoint,
    LunaHistoryPrefix? prefix,
  ) => [
    ...?prefix?.recalled,
    for (final i in LunaChatStorage.recalledMemoryPositions(
      messages,
      checkpoint.indexedCount - (prefix?.count ?? 0),
    ))
      messages[i].id,
  ];

  Future<MemoryCheckpointDto?> _syncIndexedRetractions(
    String conversationId,
    String cardId,
    MemoryCheckpointDto checkpoint,
    List<String> recalled,
  ) async {
    if (recalled.length <= checkpoint.recalledCount) return checkpoint;
    final updated = await LunaRustBridge.syncIndexedRetractions(
      conversationId,
      cardId,
      recalled,
      checkpoint.historyVersion,
    );
    return updated?.indexedCount == checkpoint.indexedCount ? updated : null;
  }

  bool _matchesIndexedAnchor(
    MemoryCheckpointDto checkpoint,
    List<LunaChatMessage> messages,
    LunaHistoryPrefix? prefix,
  ) {
    final count = checkpoint.indexedCount - (prefix?.count ?? 0);
    if (checkpoint.indexedCount == 0) return prefix == null;
    if (count <= 0 || count > messages.length) return false;
    final anchor = messages[count - 1];
    return anchor.id == checkpoint.lastMessageId &&
        (anchor.sentAtMs ?? 0) == checkpoint.lastSentAtMs &&
        anchor.isUser == checkpoint.lastIsUser;
  }

  Future<int> _memoryPromptStart(
    String conversationId,
    String cardId,
    List<LunaChatMessage> messages,
    LunaHistoryPrefix? prefix,
  ) async {
    await _memoryReconciliation;
    try {
      final checkpoint = await LunaRustBridge.conversationMemoryCheckpoint(
        conversationId: conversationId,
        cardId: cardId,
      );
      if (checkpoint != null &&
          _matchesIndexedAnchor(checkpoint, messages, prefix)) {
        final recalled = _recalledIds(messages, checkpoint, prefix);
        final current = await _syncIndexedRetractions(
          conversationId,
          cardId,
          checkpoint,
          recalled,
        );
        if (current != null && current.recalledCount == recalled.length) {
          // A negative start requests earlier history for this turn only.
          return current.retainedStart - (prefix?.count ?? 0);
        }
      }
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.memoryReadFailed);
    }
    // A stale index is not permission to materialize an unbounded transcript.
    // Keep the latest complete exchanges until reconciliation catches up.
    final floor = math.max(0, messages.length - 128);
    if (floor == 0) return 0;
    for (var i = floor; i < messages.length; i++) {
      if (messages[i].isUser && !messages[i - 1].isUser) return i;
    }
    return floor;
  }

  void _scheduleReflection(String cardId, {bool doNow = false}) {
    if (!LunaRustBridge.hasMemoryStorage) return;
    _reflectionTimers.remove(cardId)?.cancel();
    _reflectionTimers[cardId] = Timer(
      doNow ? Duration.zero : const Duration(seconds: 25),
      () {
        _reflectionTimers.remove(cardId);
        if (_disposed || LunaRustBridge.characterCard(cardId) == null) return;
        runLunaDetached(
          _reflectMemory(cardId, idle: !doNow),
          LunaEvent.memoryReflectFailed,
        );
      },
    );
  }

  Future<void> _reflectMemory(String cardId, {required bool idle}) async {
    final request = LunaRustBridge.beginMemoryRequest(cardId);
    if (request == null) return;
    try {
      await LunaRustBridge.reflectMemory(
        cardId,
        idle: idle,
        requestId: request,
      );
    } finally {
      LunaRustBridge.finishMemoryRequest(cardId, request);
    }
  }
}
