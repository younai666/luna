part of '../luna_rust_bridge.dart';

abstract final class _LunaMemoryBridge {
  static const int _fallbackImpressionLimit = 560;

  static final ValueNotifier<CharacterMemoryVaultDto> activeCharacterMemory =
      ValueNotifier<CharacterMemoryVaultDto>(
        const CharacterMemoryVaultDto(
          cardId: 'luna_default',
          cardName: 'Luna',
          summary: '',
          impressionLimit: _fallbackImpressionLimit,
          entries: <MemoryEntryDto>[],
          recentBackground: <RecentMemoryBackgroundDto>[],
          updatedAtMs: 0,
          totalTurnsIngested: 0,
          manualImpression: false,
          impressionSources: <PortraitSourceDto>[],
          dreamTopics: <DreamTopicDto>[],
          lastDreamAtMs: 0,
        ),
      );

  static final Map<String, CharacterMemoryVaultDto> _fallbackMemoryVaults =
      <String, CharacterMemoryVaultDto>{};
  static final _memoryRequests = <String, Set<int>>{};

  static int? beginMemoryRequest(String cardId) {
    final request = LunaRustBridge.beginRequest();
    if (request != null) {
      (_memoryRequests[cardId] ??= {}).add(request);
    }
    return request;
  }

  static void finishMemoryRequest(String cardId, int request) {
    final active = _memoryRequests[cardId];
    if (active == null || !active.remove(request)) return;
    if (active.isEmpty) _memoryRequests.remove(cardId);
    LunaRustBridge.cancelRequest(request);
  }

  static void cancelMemoryMaintenance({String? cardId}) {
    for (final id
        in cardId == null ? _memoryRequests.keys.toList() : [cardId]) {
      for (final request in _memoryRequests.remove(id) ?? const <int>{}) {
        LunaRustBridge.cancelRequest(request);
      }
    }
  }

  static String get _today =>
      _LunaChatBridge.formatDeviceLocalTime(DateTime.now()).substring(0, 10);

  static Future<int> countMemoryEntries(String cardId) async {
    await LunaRustBridge.ensureInitialized();
    _LunaProfileBridge._requireCard(cardId);
    if (LunaRustBridge._modelApiReady && LunaRustBridge.hasMemoryStorage) {
      return countCharacterMemoryEntries(cardId: cardId);
    }
    return _fallbackMemoryVaults[cardId]?.entries.length ?? 0;
  }

  static Future<MemoryVaultCountDto> countMemorySummary(String cardId) async {
    await LunaRustBridge.ensureInitialized();
    _LunaProfileBridge._requireCard(cardId);
    if (LunaRustBridge.hasMemoryStorage) {
      return countCharacterMemorySummary(cardId: cardId, today: _today);
    }
    final entries = _fallbackMemoryVaults[cardId]?.entries ?? const [];
    final visible = entries.where((e) => e.active).length;
    final pending = entries.where((e) => e.active && e.pendingReview).length;
    return MemoryVaultCountDto(
      visibleCount: visible,
      pendingReviewCount: pending,
    );
  }

  static Future<CharacterMemoryVaultDto> resolveMemoryPendingReview({
    required String cardId,
    required String entryId,
    required bool accept,
    String? editedContent,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (LunaRustBridge.hasMemoryStorage) {
      return _publishMemory(
        await resolvePendingReview(
          cardId: cardId,
          entryId: entryId,
          accept: accept,
          editedContent: editedContent,
          today: _today,
        ),
      );
    }
    final previous = await loadMemoryVault(cardId: cardId);
    final entries = previous.entries.toList();
    final index = entries.indexWhere((e) => e.id == entryId);
    if (index < 0) throw StateError('这条记忆已变更');
    if (!accept) {
      entries.removeAt(index);
      return _saveFallbackMemory(cardId, entries: entries);
    }
    final entry = entries[index];
    final nextText = editedContent?.trim().isNotEmpty == true
        ? editedContent!.trim()
        : entry.content;
    entries[index] = MemoryEntryDto(
      id: entry.id,
      content: nextText,
      editableContent: nextText,
      importance: entry.importance,
      pinned: entry.pinned,
      active: true,
      activation: MemoryActivation.active,
      pendingReview: false,
      createdAtMs: entry.createdAtMs,
      updatedAtMs: DateTime.now().millisecondsSinceEpoch,
      sourceScope: entry.sourceScope,
      sourceGroupName: entry.sourceGroupName,
      origin: entry.origin,
      evidenceCount: entry.evidenceCount,
      evidenceOn: entry.evidenceOn,
      sharedGroupCount: entry.sharedGroupCount,
      previousContent: entry.previousContent,
    );
    return _saveFallbackMemory(cardId, entries: entries);
  }

  static Future<GroupMemoryVaultDto> loadGroupMemoryVault(
    String groupId,
  ) async {
    await LunaRustBridge.ensureInitialized();
    if (!LunaRustBridge.hasMemoryStorage) {
      return GroupMemoryVaultDto(
        groupId: groupId,
        lore: const [],
        relations: const [],
        sharedNotes: const [],
      );
    }
    return loadGroupMemory(groupId: groupId);
  }

  static Future<GroupMemoryPageDto> loadGroupMemoryVaultPage(
    String groupId, {
    int loreOffset = 0,
    int loreLimit = 50,
    int relationsOffset = 0,
    int relationsLimit = 50,
    int sharedOffset = 0,
    int sharedLimit = 50,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (!LunaRustBridge.hasMemoryStorage) {
      return GroupMemoryPageDto(
        groupId: groupId,
        lore: const [],
        loreTotal: 0,
        loreHasMore: false,
        relations: const [],
        relationsTotal: 0,
        relationsHasMore: false,
        sharedNotes: const [],
        sharedNotesTotal: 0,
        sharedNotesHasMore: false,
      );
    }
    return loadGroupMemoryPage(
      groupId: groupId,
      loreOffset: loreOffset,
      loreLimit: loreLimit,
      relationsOffset: relationsOffset,
      relationsLimit: relationsLimit,
      sharedOffset: sharedOffset,
      sharedLimit: sharedLimit,
    );
  }

  static Future<NoteDetailDto> loadMemoryDetail({
    required String cardId,
    required String entryId,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (!LunaRustBridge.hasMemoryStorage) {
      throw StateError('记忆存储尚未初始化');
    }
    return memoryDetail(cardId: cardId, entryId: entryId);
  }

  static Future<CharacterMemoryVaultDto> updateMemoryAudience({
    required String cardId,
    required String entryId,
    required String projection,
    required List<String> groups,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (LunaRustBridge.hasMemoryStorage) {
      await setMemoryAudience(
        cardId: cardId,
        entryId: entryId,
        projection: projection,
        groups: groups,
      );
    }
    return loadMemoryVault(cardId: cardId);
  }

  static Future<void> removeGroupLore({
    required String groupId,
    required String loreId,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (!LunaRustBridge.hasMemoryStorage) return;
    await deleteGroupLore(groupId: groupId, loreId: loreId);
  }

  static Future<void> removeGroupRelation({
    required String groupId,
    required String fromCardId,
    required String toCardId,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (!LunaRustBridge.hasMemoryStorage) return;
    await deleteGroupRelation(
      groupId: groupId,
      fromCardId: fromCardId,
      toCardId: toCardId,
    );
  }

  static Future<List<PrivateChatSearchHitDto>> searchDmMessages({
    required String conversationId,
    required String cardId,
    required String query,
    String? speakerFilter,
    int limit = 50,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (!LunaRustBridge.hasMemoryStorage) return const [];
    return searchPrivateChatMessages(
      conversationId: conversationId,
      cardId: cardId,
      query: query,
      speakerFilter: speakerFilter,
      limit: limit,
    );
  }

  static Future<MemoryCheckpointDto?> conversationMemoryCheckpoint({
    required String conversationId,
    required String cardId,
  }) async {
    if (!LunaRustBridge.hasMemoryStorage) return null;
    return readMemoryCheckpoint(conversationId: conversationId, cardId: cardId);
  }

  static Future<MemoryCheckpointDto?> syncMemoryHistory(
    MemoryHistorySyncDto history,
  ) => syncConversationMemoryHistory(history: history);

  static Future<MemoryCheckpointDto?> syncIndexedRetractions(
    String conversationId,
    String cardId,
    List<String> ids,
    int version,
  ) => syncMemoryRetractions(
    conversationId: conversationId,
    cardId: cardId,
    messageIds: ids,
    historyVersion: version,
  );

  static Future<void> reconcileStoredMemory(List<String> conversationIds) =>
      reconcileMemoryHistory(conversationIds: conversationIds);

  static Future<void> deleteMemoryHistory(
    String conversationId,
    String cardId,
  ) async {
    if (!LunaRustBridge.hasMemoryStorage) return;
    await deleteConversationMemoryHistory(
      conversationId: conversationId,
      cardId: cardId,
    );
  }

  static Future<MemoryMaintenanceDto> observeMemory({
    required String conversationId,
    required String cardId,
    required int requestId,
    required bool flushTail,
  }) async {
    final result = await observeConversationMemory(
      conversationId: conversationId,
      cardId: cardId,
      today: _today,
      requestId: requestId,
      flushTail: flushTail,
    );
    if (result.committed &&
        _LunaProfileBridge.activeCharacterCard.id == cardId) {
      await LunaRustBridge._refreshActiveMemory();
    }
    return result;
  }

  static Future<void> reflectMemory(
    String cardId, {
    required bool idle,
    required int requestId,
  }) async {
    final ready = _LunaModelBridge.isLiveProviderReadyFor(cardId);
    if (ready &&
        Platform.isAndroid &&
        await LunaBackgroundBridge.deferReflection(cardId)) {
      return;
    }
    final changed = await reflectCharacterMemory(
      cardId: cardId,
      today: _today,
      idle: idle,
      allowRemote: ready,
      requestId: requestId,
    );
    if (changed && _LunaProfileBridge.activeCharacterCard.id == cardId) {
      await LunaRustBridge._refreshActiveMemory();
    }
  }

  static CharacterMemoryVaultDto _fallbackMemoryFor(String id, String name) =>
      _fallbackMemoryVaults.putIfAbsent(
        id,
        () => CharacterMemoryVaultDto(
          cardId: id,
          cardName: name,
          summary: '',
          impressionLimit: _fallbackImpressionLimit,
          entries: const [],
          recentBackground: const [],
          updatedAtMs: 0,
          totalTurnsIngested: 0,
          manualImpression: false,
          impressionSources: const [],
          dreamTopics: const [],
          lastDreamAtMs: 0,
        ),
      );

  static CharacterMemoryVaultDto _publishMemory(CharacterMemoryVaultDto vault) {
    final current = activeCharacterMemory.value;
    if (_LunaProfileBridge.activeCharacterCard.id == vault.cardId &&
        (current.cardId != vault.cardId ||
            current.updatedAtMs <= vault.updatedAtMs)) {
      activeCharacterMemory.value = vault;
    }
    return vault;
  }

  static Future<CharacterMemoryVaultDto> loadMemoryVault({
    String? cardId,
  }) async {
    await LunaRustBridge.ensureInitialized();
    final card = cardId == null
        ? _LunaProfileBridge.activeCharacterCard
        : _LunaProfileBridge.characterCard(cardId);
    if (card == null) throw StateError('该角色卡已删除');
    final vault = LunaRustBridge.hasMemoryStorage
        ? await loadCharacterMemory(cardId: card.id, today: _today)
        : _fallbackMemoryFor(card.id, card.name);
    return _publishMemory(vault);
  }

  static Future<CharacterMemoryPageDto> loadMemoryVaultPage({
    String? cardId,
    String? query,
    int offset = 0,
    int limit = 50,
  }) async {
    await LunaRustBridge.ensureInitialized();
    final card = cardId == null
        ? _LunaProfileBridge.activeCharacterCard
        : _LunaProfileBridge.characterCard(cardId);
    if (card == null) throw StateError('该角色卡已删除');
    if (LunaRustBridge.hasMemoryStorage) {
      final page = await loadCharacterMemoryPage(
        cardId: card.id,
        today: _today,
        query: query?.trim().isEmpty == true ? null : query!.trim(),
        offset: offset,
        limit: limit,
      );
      if (offset == 0 && (query == null || query.trim().isEmpty)) {
        final current = activeCharacterMemory.value;
        if (_LunaProfileBridge.activeCharacterCard.id == page.cardId &&
            (current.cardId != page.cardId ||
                current.updatedAtMs < page.updatedAtMs)) {
          activeCharacterMemory.value = CharacterMemoryVaultDto(
            cardId: page.cardId,
            cardName: page.cardName,
            summary: page.summary,
            impressionLimit: page.impressionLimit,
            entries: [...page.pendingReviews, ...page.entries],
            recentBackground: page.recentBackground,
            updatedAtMs: page.updatedAtMs,
            totalTurnsIngested: page.totalTurnsIngested,
            manualImpression: page.manualImpression,
            impressionSources: page.impressionSources,
            dreamTopics: page.dreamTopics,
            lastDreamAtMs: page.lastDreamAtMs,
          );
        }
      }
      return page;
    }
    final fallback = _fallbackMemoryFor(card.id, card.name);
    final active = fallback.entries.where((e) => e.active).toList()
      ..sort((a, b) {
        if (a.pinned != b.pinned) return a.pinned ? -1 : 1;
        final byTime = b.createdAtMs.compareTo(a.createdAtMs);
        return byTime != 0 ? byTime : a.id.compareTo(b.id);
      });
    final pendingReviews = [
      for (final e in active)
        if (e.pendingReview) e,
    ];
    final q = query?.trim().toLowerCase() ?? '';
    final filtered = [
      for (final e in active)
        if (!e.pendingReview &&
            (q.isEmpty ||
                e.content.toLowerCase().contains(q) ||
                (e.sourceGroupName?.toLowerCase().contains(q) ?? false)))
          e,
    ];
    final safeLimit = limit.clamp(1, 200);
    final safeOffset = offset.clamp(0, filtered.length);
    final slice = filtered.skip(safeOffset).take(safeLimit).toList();
    final nextOffset = safeOffset + slice.length;
    return CharacterMemoryPageDto(
      cardId: fallback.cardId,
      cardName: fallback.cardName,
      summary: fallback.summary,
      impressionLimit: fallback.impressionLimit,
      pendingReviews: pendingReviews,
      entries: slice,
      recentBackground: fallback.recentBackground,
      updatedAtMs: fallback.updatedAtMs,
      totalTurnsIngested: fallback.totalTurnsIngested,
      manualImpression: fallback.manualImpression,
      impressionSources: fallback.impressionSources,
      dreamTopics: fallback.dreamTopics,
      lastDreamAtMs: fallback.lastDreamAtMs,
      totalEntries: filtered.length,
      totalAllEntries: fallback.entries.length,
      hasMore: nextOffset < filtered.length,
      nextOffset: nextOffset,
    );
  }

  static CharacterMemoryVaultDto _saveFallbackMemory(
    String cardId, {
    String? summary,
    List<MemoryEntryDto>? entries,
    List<RecentMemoryBackgroundDto>? recentBackground,
  }) {
    final card = _LunaProfileBridge.characterCard(cardId);
    if (card == null) throw StateError('该角色卡已删除');
    final before = _fallbackMemoryFor(card.id, card.name);
    final updated = CharacterMemoryVaultDto(
      cardId: cardId,
      cardName: card.name,
      summary: summary ?? before.summary,
      impressionLimit: before.impressionLimit,
      entries: List.unmodifiable(entries ?? before.entries),
      recentBackground: List.unmodifiable(
        recentBackground ?? before.recentBackground,
      ),
      updatedAtMs: before.updatedAtMs + 1,
      totalTurnsIngested: before.totalTurnsIngested,
      manualImpression: summary != null ? true : before.manualImpression,
      impressionSources: before.impressionSources,
      dreamTopics: before.dreamTopics,
      lastDreamAtMs: before.lastDreamAtMs,
    );
    _fallbackMemoryVaults[cardId] = updated;
    return _publishMemory(updated);
  }

  static Future<CharacterMemoryVaultDto> saveMemoryEntry({
    required String cardId,
    String? entryId,
    required String content,
    required int importance,
    required bool pinned,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (LunaRustBridge.hasMemoryStorage) {
      return _publishMemory(
        await addOrUpdateMemoryEntry(
          cardId: cardId,
          entryId: entryId,
          content: content,
          importance: importance,
          pinned: pinned,
          today: _today,
        ),
      );
    }
    final previous = await loadMemoryVault(cardId: cardId);
    final text = content.trim();
    if (text.isEmpty || text.runes.length > 180) throw StateError('记忆内容无效');
    final now = DateTime.now().millisecondsSinceEpoch;
    final existing = previous.entries
        .where((entry) => entry.id == entryId)
        .firstOrNull;
    if (entryId != null && existing == null) throw StateError('这条记忆已变更');
    return _saveFallbackMemory(
      cardId,
      entries: [
        ...previous.entries.where((entry) => entry.id != entryId),
        MemoryEntryDto(
          pendingReview: false,
          id: entryId ?? 'memory_$now-${previous.updatedAtMs}',
          content: text,
          editableContent: text,
          importance: importance,
          pinned: pinned,
          active: true,
          activation: pinned
              ? MemoryActivation.active
              : existing?.activation ?? MemoryActivation.active,
          createdAtMs: existing?.createdAtMs ?? now,
          updatedAtMs: now,
          sourceScope: existing?.sourceScope ?? 'dm',
          sourceGroupName: existing?.sourceGroupName,
          origin: existing?.origin ?? 1,
          evidenceCount: existing?.evidenceCount ?? 1,
          evidenceOn: existing?.evidenceOn ?? _today,
          sharedGroupCount: existing?.sharedGroupCount ?? 0,
          previousContent: existing?.previousContent,
        ),
      ],
    );
  }

  static Future<CharacterMemoryVaultDto> toggleMemoryPin({
    required String cardId,
    required String entryId,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (LunaRustBridge.hasMemoryStorage) {
      return _publishMemory(
        await toggleMemoryEntryPin(
          cardId: cardId,
          entryId: entryId,
          today: _today,
        ),
      );
    }
    return _setFallbackMemoryState(
      cardId,
      entryId,
      (entry) => !entry.pinned,
      MemoryActivation.active,
    );
  }

  static Future<CharacterMemoryVaultDto> setMemoryArchived({
    required String cardId,
    required String entryId,
    required bool archived,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (LunaRustBridge.hasMemoryStorage) {
      return _publishMemory(
        await setMemoryEntryArchived(
          cardId: cardId,
          entryId: entryId,
          archived: archived,
          today: _today,
        ),
      );
    }
    return _setFallbackMemoryState(
      cardId,
      entryId,
      (entry) => !archived && entry.pinned,
      archived ? MemoryActivation.archived : MemoryActivation.active,
    );
  }

  static Future<CharacterMemoryVaultDto> _setFallbackMemoryState(
    String cardId,
    String entryId,
    bool Function(MemoryEntryDto) pinned,
    MemoryActivation activation,
  ) async {
    final previous = await loadMemoryVault(cardId: cardId);
    final entries = previous.entries.toList();
    final index = entries.indexWhere(
      (entry) => entry.id == entryId && entry.active,
    );
    if (index < 0) throw StateError('这条记忆已变更');
    final entry = entries[index];
    entries[index] = MemoryEntryDto(
      pendingReview: false,
      id: entry.id,
      content: entry.content,
      editableContent: entry.editableContent,
      importance: entry.importance,
      pinned: pinned(entry),
      active: true,
      activation: activation,
      createdAtMs: entry.createdAtMs,
      updatedAtMs: DateTime.now().millisecondsSinceEpoch,
      sourceScope: entry.sourceScope,
      sourceGroupName: entry.sourceGroupName,
      origin: entry.origin,
      evidenceCount: entry.evidenceCount,
      evidenceOn: entry.evidenceOn,
      sharedGroupCount: entry.sharedGroupCount,
      previousContent: entry.previousContent,
    );
    return _saveFallbackMemory(cardId, entries: entries);
  }

  static Future<CharacterMemoryVaultDto> removeRecentMemoryBackground({
    required String cardId,
    required RecentMemoryBackgroundDto background,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (!LunaRustBridge.hasMemoryStorage) throw StateError('这段语境已变更');
    return _publishMemory(
      await deleteRecentMemoryBackground(
        cardId: cardId,
        conversationId: background.conversationId,
        backgroundId: background.id,
        today: _today,
      ),
    );
  }

  static Future<CharacterMemoryVaultDto> removeMemoryEntry({
    required String cardId,
    required String entryId,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (LunaRustBridge.hasMemoryStorage) {
      return _publishMemory(
        await deleteMemoryEntry(
          cardId: cardId,
          entryId: entryId,
          today: _today,
        ),
      );
    }
    final previous = await loadMemoryVault(cardId: cardId);
    return _saveFallbackMemory(
      cardId,
      entries: previous.entries.where((entry) => entry.id != entryId).toList(),
    );
  }

  static Future<CharacterMemoryVaultDto> saveMemorySummary({
    required String cardId,
    required String summary,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (LunaRustBridge.hasMemoryStorage) {
      return _publishMemory(
        await updateCharacterMemorySummary(
          cardId: cardId,
          summary: summary,
          today: _today,
        ),
      );
    }
    final text = summary.trim();
    if (text.runes.length > _fallbackImpressionLimit) {
      throw StateError('核心印象最多 $_fallbackImpressionLimit 字');
    }
    return _saveFallbackMemory(cardId, summary: text);
  }

  static Future<CharacterMemoryVaultDto> wipeCharacterMemory({
    required String cardId,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (LunaRustBridge.hasMemoryStorage) {
      cancelMemoryMaintenance(cardId: cardId);
      return _publishMemory(
        await clearCharacterMemory(cardId: cardId, today: _today),
      );
    }
    return _saveFallbackMemory(
      cardId,
      summary: '',
      entries: const [],
      recentBackground: const [],
    );
  }

  static Future<CharacterMemoryVaultDto> regenerateMemorySummary({
    required String cardId,
    bool overwriteManualImpression = false,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (LunaRustBridge.hasMemoryStorage) {
      final request = beginMemoryRequest(cardId);
      if (request == null) throw StateError('记忆存储尚未初始化');
      try {
        await LunaRustBridge.syncHistoryBeforeMemoryRefresh?.call(cardId);
        return _publishMemory(
          await refreshCharacterMemorySummary(
            cardId: cardId,
            today: _today,
            requestId: request,
            overwriteManualImpression: overwriteManualImpression,
          ),
        );
      } finally {
        finishMemoryRequest(cardId, request);
      }
    }
    final previous = await loadMemoryVault(cardId: cardId);
    if (previous.entries.isNotEmpty) throw StateError('请先配置文本模型');
    return previous;
  }
}
