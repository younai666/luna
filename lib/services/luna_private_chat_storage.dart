part of 'luna_chat_storage.dart';

typedef LunaChatPreview = ({LunaChatMessage? message, int? lastAtMs});
typedef LunaChatCatalog = ({
  LunaChatHistorySnapshot history,
  Map<String, LunaChatPreview> previews,
  Set<String> deferredConversationIds,
});

typedef LunaHistoryPrefix = ({
  int before,
  int count,
  List<String> recalled,
  Map<String, LunaChatMessage> sources,
});
typedef LunaHistoryPage = ({
  List<LunaChatMessage> messages,
  LunaHistoryPrefix? prefix,
});

abstract final class LunaPrivateChatStorage {
  static Future<PrivateChatDatabase> _open() async {
    final dir = await LunaChatStorage._resolveStorageDir();
    if (dir == null) throw '无法取得单聊存储目录';
    return (LunaChatStorage.openPrivateChatForTest ??
        (dir) => openPrivateChatDatabase(dataDir: dir))(dir);
  }

  static Future<PrivateChatDatabase> get _database =>
      LunaChatStorage._privateDatabase ??= _open();

  static Future<LunaChatCatalog?> loadCatalog() async {
    if (!LunaChatStorage.isPersistenceAvailable) return null;
    final catalog = await (await _database).catalog();
    return (
      history: LunaChatHistorySnapshot(
        conversations: [
          for (final head in catalog.conversations)
            _decodeConversation(head.conversation),
        ],
        messagesByConversation: const {},
        activeConversationId: catalog.state.activeConversationId,
        conversationSeq: catalog.state.conversationSeq.toInt(),
        messageSeq: catalog.state.messageSeq.toInt(),
        messageIdsNormalized: catalog.state.uniqueMessageIds,
        sentComposerDrafts: {
          for (final draft in catalog.sentDrafts)
            draft.scope: draft.revision!.toInt(),
        },
      ),
      previews: {
        for (final head in catalog.conversations)
          head.conversation.id: (
            message: head.latest == null ? null : _decodeMessage(head.latest!),
            lastAtMs: head.lastAtMs?.toInt(),
          ),
      },
      deferredConversationIds: {
        for (final head in catalog.conversations)
          if (head.hasDeferredReply) head.conversation.id,
      },
    );
  }

  static const pageSize = 192;
  static const _maxFeedPages = 8;
  static const _maxFailedGroupSteps = 32;

  static Future<LunaHistoryPage> loadPage(
    String id, {
    LunaHistoryPrefix? previous,
    String? draftQuote,
    bool resolveQuotes = true,
    bool forFeed = false,
  }) async {
    final db = await _database;
    // A long call can fill a whole page with hidden speech. Keep older
    // bubbles reachable while bounding per-load paging to avoid startup stalls.
    var cursor = _int64(previous?.before);
    final pages = <List<LunaChatMessage>>[];
    var bubbles = 0;
    var feedPages = 0;
    do {
      final page = await db.page(
        conversationId: id,
        before: cursor,
        limit: pageSize,
      );
      cursor = page.nextBefore;
      final chunk = page.messages.map(_decodeMessage).toList();
      pages.add(chunk);
      feedPages++;
      if (!forFeed) break;
      bubbles += chunk
          .where((m) => !m.isCallTranscript && !m.replyDeferred)
          .length;
    } while (cursor != null && bubbles < 24 && feedPages < _maxFeedPages);
    final rows = pages.length == 1
        ? pages.single
        : [for (final page in pages.reversed) ...page];
    // A retry must own the entire failed send, even at a page boundary,
    // with a hard step cap against pathological history corruption.
    final group = rows.firstOrNull?.failedReplyGroupId;
    if (group != null) {
      final rest = <LunaChatMessage>[];
      var steps = 0;
      while (cursor != null && steps < _maxFailedGroupSteps) {
        final prior = await db.page(
          conversationId: id,
          before: cursor,
          limit: 1,
        );
        if (prior.messages.isEmpty) break;
        final message = _decodeMessage(prior.messages.single);
        if (message.failedReplyGroupId != group) break;
        rest.add(message);
        cursor = prior.nextBefore;
        steps++;
      }
      rows.insertAll(0, rest.reversed);
    }
    final messages = List<LunaChatMessage>.unmodifiable(rows);
    if (cursor == null) return (messages: messages, prefix: null);
    final int count;
    final List<String> recalled;
    if (previous == null) {
      final prefix = await db.historyPrefix(conversationId: id, before: cursor);
      count = prefix.indexedRows;
      recalled = prefix.recalledIds;
    } else {
      final indexed = LunaChatStorage.messagesForMemory(messages);
      count = previous.count - indexed.length;
      recalled = previous.recalled
          .take(
            previous.recalled.length -
                indexed.where((m) => m.isRecalled).length,
          )
          .toList();
    }
    final ids = <String>{
      ?draftQuote,
      if (resolveQuotes)
        for (final m in messages) ?m.replyToMessageId,
    };
    ids.removeAll(previous?.sources.keys ?? const []);
    ids.removeAll(messages.map((m) => m.id));
    final fetched = ids.isEmpty
        ? const <String, LunaChatMessage>{}
        : await quoteSources(id, ids, cursor.toInt());
    // Snapshot after the await: a concurrent reply may have added sources.
    final sources = <String, LunaChatMessage>{
      ...?previous?.sources,
      ...fetched,
    };
    if (sources.isNotEmpty) {
      for (final m in messages) {
        sources.remove(m.id);
      }
    }
    return (
      messages: messages,
      prefix: (
        before: cursor.toInt(),
        count: count,
        recalled: recalled,
        sources: sources,
      ),
    );
  }

  static Future<Map<String, LunaChatMessage>> quoteSources(
    String id,
    Set<String> ids,
    int before,
  ) async => {
    for (final row in await (await _database).quoteSources(
      conversationId: id,
      ids: ids.toList(),
      before: _int64(before)!,
    ))
      row.id: _decodeMessage(row),
  };

  // Complete snapshots are reserved for migration, recovery and media cleanup.
  static Future<List<LunaChatMessage>> loadMessages(
    String conversationId, {
    int? beforePosition,
  }) async {
    final db = await _database;
    final pages = <List<LunaChatMessage>>[];
    PlatformInt64? before = _int64(beforePosition);
    do {
      final page = await db.page(
        conversationId: conversationId,
        before: before,
        limit: 2048,
      );
      pages.add(page.messages.map(_decodeMessage).toList(growable: false));
      before = page.nextBefore;
    } while (before != null);
    return List.unmodifiable([for (final page in pages.reversed) ...page]);
  }

  static Future<List<LunaChatMessage>> sourceWindow(
    String conversationId,
    String id,
  ) async => [
    for (final row in await (await _database).sourceWindow(
      conversationId: conversationId,
      id: id,
    ))
      _decodeMessage(row),
  ];

  static Future<bool> hasQuote(String conversationId, String messageId) async =>
      (await _database).hasQuote(conversationId: conversationId, id: messageId);

  static Future<List<PrivateChatComposerDraftDto>>
  _readComposerDrafts() async => (await _database).composerDrafts();

  static Future<void> _saveComposerDrafts(
    List<PrivateChatComposerDraftDto> drafts,
    List<String> deleted,
  ) async => (await _database).saveComposerDrafts(
    drafts: drafts,
    deletedScopes: deleted,
  );

  static Future<bool> commit(PrivateChatBatchDto batch) {
    if (!LunaChatStorage.isPersistenceAvailable) return Future.value(false);
    LunaChatStorage._pendingCommits.addLast(batch);
    LunaChatStorage._commitBackoffUntil = null;
    return LunaChatStorage.flushPending();
  }

  static bool _isTransientSqliteError(String message) {
    final lower = message.toLowerCase();
    return lower.contains('sqlite_busy') ||
        lower.contains('sqlite_locked') ||
        lower.contains('database is locked') ||
        lower.contains('database table is locked') ||
        lower.contains('busy');
  }

  static Future<bool> _drainCommits() async {
    final queue = LunaChatStorage._pendingCommits;
    try {
      final backoff = LunaChatStorage._commitBackoffUntil;
      if (backoff != null && DateTime.now().isBefore(backoff)) {
        return false;
      }
      final db = await _database;
      while (queue.isNotEmpty) {
        var transientRetries = 0;
        while (true) {
          try {
            await db.commit(batch: queue.first);
            queue.removeFirst();
            LunaChatStorage._commitFailureCount = 0;
            LunaChatStorage._commitBackoffUntil = null;
            break;
          } on String catch (error) {
            final transient = _isTransientSqliteError(error);
            if (transient && transientRetries < 2) {
              transientRetries++;
              await Future<void>.delayed(
                Duration(milliseconds: 50 << transientRetries),
              );
              continue;
            }
            rethrow;
          }
        }
      }
      return true;
    } on String catch (error) {
      if (kDebugMode) debugPrint('[LunaChatStorage] $error');
      final transient = _isTransientSqliteError(error);
      final attempts = ++LunaChatStorage._commitFailureCount;
      final shift = min(attempts, 4);
      final delay = transient
          ? Duration(milliseconds: min(2000, 200 << shift))
          : Duration(seconds: min(30, 2 << shift));
      LunaChatStorage._commitBackoffUntil = DateTime.now().add(delay);
      final kind = transient ? 'transient' : 'deterministic';
      LunaDiagnostics.record(
        LunaEvent.storageFailed,
        detail: '$kind: $error',
      );
      return false;
    } finally {
      LunaChatStorage._writer = null;
    }
  }

  static Future<bool> commitConversationMerge(
    LunaChatHistorySnapshot original,
    LunaChatHistorySnapshot replacement,
  ) {
    final before = {for (final chat in original.conversations) chat.id: chat};
    final after = {
      for (final chat in replacement.conversations)
        if (!chat.isGroup) chat.id: chat,
    };
    return commit(
      PrivateChatBatchDto(
        conversations: [
          for (final chat in after.values.toList().reversed)
            if (!identical(chat, before[chat.id])) conversationDto(chat),
        ],
        deletedIds: [
          for (final chat in before.values)
            if (!chat.isGroup && !after.containsKey(chat.id)) chat.id,
        ],
        edits: [
          for (final MapEntry(:key, :value)
              in replacement.messagesByConversation.entries)
            if (after.containsKey(key))
              ?messageEdit(
                key,
                original.messagesByConversation[key] ?? const [],
                value,
              ),
        ],
        state: stateDto(
          replacement.activeConversationId,
          replacement.conversationSeq,
          replacement.messageSeq,
        ),
        drafts: const [],
      ),
    );
  }

  static PrivateChatStateDto stateDto(
    String? active,
    int conversations,
    int messages,
  ) => PrivateChatStateDto(
    activeConversationId: active,
    conversationSeq: PlatformInt64Util.from(conversations),
    messageSeq: PlatformInt64Util.from(messages),
    uniqueMessageIds: true,
  );

  static PrivateChatConversationDto conversationDto(
    LunaConversationSummary chat,
  ) => PrivateChatConversationDto(
    id: chat.id,
    cardId: chat.characterCardId,
    title: chat.title,
    pinned: chat.isPinned,
    archived: chat.isArchived,
    unreadCount: chat.hasUnread ? 1 : 0,
  );

  static LunaConversationSummary _decodeConversation(
    PrivateChatConversationDto row,
  ) => LunaConversationSummary(
    id: row.id,
    characterCardId: row.cardId,
    title: row.title,
    isPinned: row.pinned,
    isArchived: row.archived,
    hasUnread: row.unreadCount != 0,
  );

  /// Keep the common prefix and suffix out of the bridge call. Existing rows
  /// retain their relative order while a reply can insert bubbles between turns.
  static PrivateChatEditDto? messageEdit(
    String conversationId,
    List<LunaChatMessage> before,
    List<LunaChatMessage> after,
  ) {
    if (identical(before, after)) return null;
    var start = 0;
    var oldEnd = before.length;
    var newEnd = after.length;
    while (start < oldEnd &&
        start < newEnd &&
        identical(before[start], after[start])) {
      start++;
    }
    if (start == oldEnd && start == newEnd) return null;
    while (oldEnd > start &&
        newEnd > start &&
        identical(before[oldEnd - 1], after[newEnd - 1])) {
      oldEnd--;
      newEnd--;
    }
    final previous = {
      for (var i = start; i < oldEnd; i++) before[i].id: before[i],
    };
    final remaining = {for (var i = start; i < newEnd; i++) after[i].id};
    final updates = <PrivateChatMessageDto>[];
    final insertions = <PrivateChatInsertionDto>[];
    var at = start;
    while (at < newEnd) {
      final message = after[at];
      final old = previous[message.id];
      if (old != null) {
        if (!identical(old, message)) updates.add(_messageDto(message));
        at++;
        continue;
      }
      final anchor = at == 0 ? null : after[at - 1].id;
      final run = <PrivateChatMessageDto>[];
      do {
        run.add(_messageDto(after[at++]));
      } while (at < newEnd && !previous.containsKey(after[at].id));
      insertions.add(PrivateChatInsertionDto(afterId: anchor, messages: run));
    }
    return PrivateChatEditDto(
      conversationId: conversationId,
      removedIds: [
        for (final id in previous.keys)
          if (!remaining.contains(id)) id,
      ],
      updates: updates,
      insertions: insertions,
    );
  }

  static PlatformInt64? _int64(int? value) =>
      value == null ? null : PlatformInt64Util.from(value);

  static PrivateChatMessageDto _messageDto(LunaChatMessage message) =>
      PrivateChatMessageDto(
        id: message.id,
        sender: message.isUser ? PrivateChatSender.user : PrivateChatSender.ai,
        text: message.text,
        isSystemEvent: message.isSystemEvent ? true : null,
        voicePath: message.voicePath,
        callId: message.callId,
        snapshotIds: message.snapshotIds,
        photos: [
          for (final photo in message.photos)
            PrivateChatPhotoDto(path: photo.path, name: photo.name),
        ],
        sticker: message.sticker == null
            ? null
            : _encodeSticker(message.sticker!),
        senderCardId: message.senderCardId,
        senderName: message.senderName,
        mentionedCardIds: message.mentionedCardIds,
        isMentionAll: message.isMentionAll,
        reactionEmoji: message.reactionEmoji,
        sentAtMs: _int64(message.sentAtMs),
        sentAtOffsetMinutes: message.sentAtOffsetMinutes,
        localDate: message.localDate,
        recall: switch (message.recall) {
          final recall? => PrivateChatRecallDto(
            text: recall.text,
            atMs: PlatformInt64Util.from(recall.atMs),
          ),
          _ => null,
        },
        replyToMessageId: message.replyToMessageId,
        replyGroupId: message.replyGroupId,
        interjectedDuringReplyId: message.interjectedDuringReplyId,
        replyTurnId: message.replyTurnId,
        replyState: switch (message.replyState) {
          LunaReplyState.pending => PrivateChatReplyState.pending,
          LunaReplyState.failed => PrivateChatReplyState.failed,
          null => null,
        },
        replyDeferred: message.replyDeferred,
        deliveryTiming: switch (message.deliveryTiming) {
          final timing? => PrivateChatTimingDto(
            typingAtMs: timing.typingAtMs,
            deliverAtMs: timing.deliverAtMs,
            pauseAtMs: timing.pauseAtMs,
            resumeAtMs: timing.resumeAtMs,
            recallUntilMs: timing.recallUntilMs,
          ),
          _ => null,
        },
      );

  static LunaChatMessage _decodeMessage(PrivateChatMessageDto row) {
    final isUser = row.sender == PrivateChatSender.user;
    // The persisted user turn may belong to a detached worker. The current
    // engine starts it as retryable and reattaches it during inbox recovery.
    final replyState =
        isUser &&
            row.replyState != null &&
            (row.replyGroupId != null || row.replyTurnId != null)
        ? LunaReplyState.failed
        : null;
    return LunaChatMessage(
      id: row.id,
      sender: isUser ? LunaMessageSender.user : LunaMessageSender.ai,
      text: row.recall == null ? row.text : '',
      voicePath: row.recall == null ? row.voicePath : null,
      callId: row.callId,
      snapshotIds: row.snapshotIds,
      photos: [
        for (final photo in row.photos)
          LunaPickedPhoto(path: photo.path, name: photo.name),
      ],
      sticker: row.sticker == null ? null : _decodeSticker(row.sticker!),
      isSystemEvent: row.isSystemEvent ?? false,
      senderCardId: row.senderCardId,
      senderName: row.senderName,
      mentionedCardIds: row.mentionedCardIds,
      isMentionAll: row.isMentionAll,
      reactionEmoji: row.reactionEmoji,
      sentAtMs: row.sentAtMs?.toInt(),
      sentAtOffsetMinutes: row.sentAtOffsetMinutes,
      localDate: row.localDate,
      recall: switch (row.recall) {
        final recall? => (text: recall.text, atMs: recall.atMs.toInt()),
        _ => null,
      },
      replyToMessageId: row.replyToMessageId,
      replyGroupId: replyState != null
          ? row.replyTurnId ?? row.replyGroupId
          : row.replyGroupId ?? (isUser ? null : row.replyTurnId),
      interjectedDuringReplyId: replyState == null
          ? null
          : row.interjectedDuringReplyId,
      replyTurnId: isUser ? null : row.replyTurnId,
      replyState: replyState,
      replyDeferred: row.replyDeferred,
      deliveryTiming: switch (row.deliveryTiming) {
        final timing? => ReplyDeliveryTiming(
          typingAtMs: timing.typingAtMs,
          deliverAtMs: timing.deliverAtMs,
          pauseAtMs: timing.pauseAtMs,
          resumeAtMs: timing.resumeAtMs,
          recallUntilMs: timing.recallUntilMs,
        ),
        _ => null,
      },
    );
  }
}

PrivateChatStickerDto _encodeSticker(LunaStickerAttachment s) =>
    PrivateChatStickerDto(
      filePath: s.filePath,
      thumbPath: s.thumbPath,
      isAnimated: s.isAnimated,
      width: s.width,
      height: s.height,
      stickerId: s.stickerId,
      sha256: s.sha256,
      mimeType: s.mimeType,
      description: s.description,
    );

LunaStickerAttachment _decodeSticker(PrivateChatStickerDto s) =>
    LunaStickerAttachment(
      filePath: s.filePath,
      thumbPath: s.thumbPath,
      isAnimated: s.isAnimated,
      width: s.width,
      height: s.height,
      stickerId: s.stickerId,
      sha256: s.sha256,
      mimeType: s.mimeType,
      description: s.description,
    );
