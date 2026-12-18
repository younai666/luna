part of '../luna_chat_engine.dart';

extension _LunaChatHistory on LunaChatEngine {
  void _evictCachedPhotos(List<LunaChatMessage> messages) {
    for (final LunaChatMessage message in messages) {
      for (final LunaPickedPhoto photo in [
        ...message.photos,
        if (message.sticker case final sticker?) sticker.firstFrame,
      ]) {
        for (final key
            in _encodedPhotoCache.keys
                .where((key) => key.$1 == photo.path)
                .toList()) {
          _removeCachedPhoto(key);
        }
      }
    }
  }

  void _stageChatMessages(
    String id,
    List<LunaChatMessage> messages, {
    bool memoryChanged = true,
  }) {
    final before = _messagesByConversation[id] ?? const [];
    _messagesByConversation[id] = List.unmodifiable(messages);
    // A display-only call record must not cancel indexing of the last utterance.
    if (memoryChanged) {
      _historyRevisions.update(
        id,
        (revision) => revision + 1,
        ifAbsent: () => 1,
      );
    }
    if (!LunaChatStorage.isPersistenceAvailable) return;
    if (LunaPrivateChatStorage.messageEdit(id, before, messages)
        case final edit?) {
      _pendingHistoryEdits.add(edit);
    }
  }

  Future<List<LunaChatMessage>> _ensureConversationHistory(
    String id, {
    bool recoverDeferred = false,
  }) {
    if (_messagesByConversation[id] case final cached?) {
      return Future.value(cached);
    }
    return _loadingHistories.putIfAbsent(id, () async {
      try {
        final draft = _composerDrafts[LunaComposerDrafts.chatScope(id)];
        final LunaHistoryPage page = recoverDeferred
            ? (
                messages: await LunaPrivateChatStorage.loadMessages(id),
                prefix: null,
              )
            : await LunaPrivateChatStorage.loadPage(
                id,
                forFeed: true,
                draftQuote: draft?.quoteId,
              );
        if (!_disposed && _conversation(id) != null) {
          if (page.prefix case final prefix?) _prefixes[id] = prefix;
          _messagesByConversation[id] = page.messages;
        }
        return page.messages;
      } finally {
        _loadingHistories.remove(id);
      }
    });
  }

  Future<void> _loadOlder(String id) => _loadingOlder.putIfAbsent(id, () async {
    try {
      final prefix = _prefixes[id]!;
      final page = await LunaPrivateChatStorage.loadPage(
        id,
        previous: prefix,
        forFeed: true,
      );
      if (_disposed || _prefixes[id]?.before != prefix.before) return;
      // Merge into the *current* tail. A send or delivery may have happened
      // during the page read. Loading old rows is not a database edit.
      _messagesByConversation[id] = List.unmodifiable([
        ...page.messages,
        ..._messagesByConversation[id]!,
      ]);
      if (page.prefix case final next?) {
        _prefixes[id] = next;
      } else {
        _prefixes.remove(id);
      }
      _emit();
    } finally {
      _loadingOlder.remove(id);
    }
  });

  // A generated reply (including detached delivery) can cite a user bubble
  // that was in the prompt, but was never loaded into this feed.
  Future<void> _resolveReplyQuotes(String id, Set<String> ids) async {
    final prefix = _prefixes[id];
    if (prefix == null || ids.isEmpty) return;
    ids.removeAll(prefix.sources.keys);
    for (final m in _messagesByConversation[id]!) {
      ids.remove(m.id);
    }
    if (ids.isEmpty) return;
    final sources = await LunaPrivateChatStorage.quoteSources(
      id,
      ids,
      prefix.before,
    );
    _prefixes[id]?.sources.addAll(sources);
  }

  Future<List<LunaChatMessage>> _historyForDeletion(String id) async {
    await _ensureConversationHistory(id);
    if (_prefixes[id] case final prefix?) {
      final older = await LunaPrivateChatStorage.loadMessages(
        id,
        beforePosition: prefix.before,
      );
      return [...older, ...?_messagesByConversation[id]];
    }
    return _messagesByConversation[id] ?? const [];
  }

  Future<bool> _persistChatChanges() async {
    if (!LunaChatStorage.isPersistenceAvailable || _historyLoadFailed) {
      return false;
    }
    final conversations = {
      for (final chat in _conversations)
        if (!chat.isGroup) chat.id: chat,
    };
    final deleted = [
      for (final id in _queuedHistoryConversations.keys)
        if (!conversations.containsKey(id)) id,
    ];
    final changed = [
      for (final chat in _conversations.reversed)
        if (!chat.isGroup &&
            !identical(chat, _queuedHistoryConversations[chat.id]))
          LunaPrivateChatStorage.conversationDto(chat),
    ];
    final state = (_activeConversationId, _conversationSeq, _messageSeq);
    final drafts = _composerDrafts.sentRevisions;
    final changedDrafts = [
      for (final scope in _queuedHistoryDrafts.keys)
        if (!drafts.containsKey(scope)) PrivateChatDraftDto(scope: scope),
      for (final MapEntry(key: scope, value: revision) in drafts.entries)
        if (_queuedHistoryDrafts[scope] != revision)
          PrivateChatDraftDto(
            scope: scope,
            revision: PlatformInt64Util.from(revision),
          ),
    ];
    if (deleted.isEmpty &&
        changed.isEmpty &&
        _pendingHistoryEdits.isEmpty &&
        state == _queuedHistoryState &&
        changedDrafts.isEmpty) {
      return LunaChatStorage.flushPending();
    }
    final edits = [
      for (final edit in _pendingHistoryEdits)
        if (conversations.containsKey(edit.conversationId)) edit,
    ];
    final saved = LunaPrivateChatStorage.commit(
      PrivateChatBatchDto(
        conversations: changed,
        deletedIds: deleted,
        edits: edits,
        state: state == _queuedHistoryState
            ? null
            : LunaPrivateChatStorage.stateDto(state.$1, state.$2, state.$3),
        drafts: changedDrafts,
      ),
    );
    _pendingHistoryEdits.clear();
    _queuedHistoryConversations = conversations;
    _queuedHistoryDrafts = drafts;
    _queuedHistoryState = state;
    return saved;
  }

  void _reportHistoryLoadFailure(String error) {
    if (kDebugMode) debugPrint('[LunaChatStorage] $error');
    LunaDiagnostics.record(LunaEvent.storageFailed);
    if (_disposed) return;
    _historyLoadFailed = true;
    _historyHydrated = true;
    _emit();
    onToast?.call(error, isError: true);
  }

  Future<LunaChatCatalog> _reconcileLegacyConversations(
    LunaChatCatalog catalog,
  ) async {
    final saved = catalog.history;
    final defaultCardId = LunaRustBridge.defaultCharacterCardId;
    final byCard = <String, List<String>>{};
    for (final chat in saved.conversations) {
      (byCard[chat.characterCardIdOr(defaultCardId)] ??= []).add(chat.id);
    }
    final original = LunaChatHistorySnapshot(
      conversations: saved.conversations,
      messagesByConversation: {
        for (final ids in byCard.values)
          if (ids.length > 1)
            for (final id in ids)
              id: await LunaPrivateChatStorage.loadMessages(id),
      },
      activeConversationId: saved.activeConversationId,
      conversationSeq: saved.conversationSeq,
      messageSeq: saved.messageSeq,
      messageIdsNormalized: saved.messageIdsNormalized,
      sentComposerDrafts: saved.sentComposerDrafts,
    );
    final merged = LunaChatStorage.consolidateByCharacterCard(
      original,
      defaultCardId: defaultCardId,
    );
    if (!merged.changed) return catalog;
    await _composerDrafts.commitConversationMerge(original, merged);
    unawaited(_composerDrafts.flush());
    return (await LunaPrivateChatStorage.loadCatalog())!;
  }

  Future<void> _hydratePersistedChatHistory() async {
    try {
      if (Platform.isAndroid) {
        await LunaRustBridge.ensureInitialized();
        if (!LunaRustBridge.hasNativeEngine) throw '单聊存储引擎尚未就绪';
      }
      var catalog = await LunaPrivateChatStorage.loadCatalog();
      await _composerDrafts.restore(
        catalog?.history,
        hasQuote: catalog == null ? null : LunaPrivateChatStorage.hasQuote,
      );
      if (_disposed) return;
      if (catalog != null) {
        catalog = await _reconcileLegacyConversations(catalog);
        if (_disposed) return;
        final snapshot = catalog.history;
        _restoredFeed = snapshot.conversations.isNotEmpty;
        _conversations.addAll(snapshot.conversations);
        _historyPreviews = catalog.previews;
        _conversationSeq = snapshot.conversationSeq;
        _messageSeq = snapshot.messageSeq;
        _activeConversationId = snapshot.activeConversationId;
        _activeCardId = _conversation(_activeConversationId)?.characterCardId;
        _queuedHistoryState = (
          _activeConversationId,
          _conversationSeq,
          _messageSeq,
        );
        _queuedHistoryConversations = {
          for (final chat in _conversations) chat.id: chat,
        };
        _queuedHistoryDrafts = snapshot.sentComposerDrafts;
        for (final id in catalog.deferredConversationIds) {
          await _ensureConversationHistory(id, recoverDeferred: true);
        }
      }
      if (_disposed) return;
      _resumeScheduledReplies();
      if (Platform.isAndroid || LunaRustBridge.hasBackgroundSyncSource) {
        await _syncBackgroundInboxInternal();
        if (_disposed) return;
        _restoredFeed |= _conversations.isNotEmpty;
      }
    } on String catch (error) {
      _reportHistoryLoadFailure(error);
      return;
    }

    _historyHydrated = true;
    for (final session in _replySessions.values) {
      _drainReplyQueue(session);
    }
    _refreshTopPillForCurrentRole();
    _emit();

    if (_conversations.isNotEmpty) {
      final conversations = _conversations.toList(growable: false);
      _memoryReconciliation = _reconcileMemory(conversations);
      runLunaDetached(_backfillMemory(conversations), LunaEvent.memoryWriteFailed);
    }
  }
}
