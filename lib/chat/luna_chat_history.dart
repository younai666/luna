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

  LunaChatHistorySnapshot _captureHistorySnapshot() {
    return LunaChatHistorySnapshot(
      conversations: List<LunaConversationSummary>.unmodifiable(_conversations),
      messagesByConversation: Map<String, List<LunaChatMessage>>.unmodifiable(
        _messagesByConversation,
      ),
      activeConversationId: _activeConversationId,
      conversationSeq: _conversationSeq,
      messageSeq: _messageSeq,
      messageIdsNormalized: true,
      sentComposerDrafts: _composerDrafts.sentRevisions,
    );
  }

  Future<bool> _persistChatHistory({bool discardBackup = false}) async {
    try {
      final saved = await LunaChatStorage.save(
        _captureHistorySnapshot(),
        discardBackup: discardBackup,
      );
      if (!saved && defaultTargetPlatform == TargetPlatform.android) {
        LunaDiagnostics.record(LunaEvent.storageFailed);
      }
      return saved;
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      return false;
    }
  }

  Future<void> _hydratePersistedChatHistory() async {
    final history = (
      LunaChatStorage.load(),
      !kIsWeb && Platform.isAndroid
          ? LunaRustBridge.ensureAppearanceReady()
          : Future<void>.value(),
    ).wait.then((result) => result.$1);
    LunaChatHistorySnapshot? snapshot;
    try {
      await _composerDrafts.restore(history);
      snapshot = await history;
      if (_disposed) return;
      if (snapshot != null && !snapshot.isEmpty) {
        final merged = LunaChatStorage.consolidateByCharacterCard(
          snapshot,
          defaultCardId: LunaRustBridge.defaultCharacterCardId,
        );
        if (merged.changed) {
          await _composerDrafts.commitConversationMerge(merged);
          unawaited(_composerDrafts.flush());
        }
        snapshot = merged.snapshot;
      }
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      if (_disposed) return;
      _historyLoadFailed = true;
      _historyHydrated = true;
      _emit();
      onToast?.call('聊天记录暂时无法读取，请重启后重试', isError: true);
      return;
    }
    if (_disposed) return;

    if (snapshot != null && !snapshot.isEmpty) {
      _restoredFeed = true;
      _conversations
        ..clear()
        ..addAll(snapshot.conversations);
      _messagesByConversation
        ..clear()
        ..addAll(snapshot.messagesByConversation);
      _conversationSeq = snapshot.conversationSeq;
      _messageSeq = snapshot.messageSeq;
      if (_activeCardId != null) {
        _activeConversationId = conversationForCard(_activeCardId!)?.id;
      }
    }
    if (Platform.isAndroid) {
      await LunaRustBridge.ensureInitialized();
      if (_disposed) return;
    }
    _resumeScheduledReplies();
    if (Platform.isAndroid || LunaRustBridge.hasBackgroundSyncSource) {
      await _syncBackgroundInboxInternal();
      if (_disposed) return;
      if (_conversations.isNotEmpty) {
        _restoredFeed = true;
        if (_activeCardId != null) {
          _activeConversationId = conversationForCard(_activeCardId!)?.id;
        }
      }
    }
    _historyHydrated = true;
    for (final session in _replySessions.values) {
      _drainInboxQueue(session);
      _drainReplyQueue(session);
    }
    _refreshTopPillForCurrentRole();
    _emit();

    if (snapshot != null || _conversations.isNotEmpty) {
      final snap = _captureHistorySnapshot();
      _memoryReconciliation = _reconcileMemory(_conversations.toList());
      runLunaDetached(_backfillMemory(snap), LunaEvent.memoryFailed);
    }
  }
}
