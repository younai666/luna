part of '../luna_rust_bridge.dart';

/// Lightweight proactive messaging state per character card (mirrors Rust
/// `ProactiveRoleConfigDto` and defaults to `enabled: false` for all roles).
@immutable
class LunaProactiveRoleConfig {
  const LunaProactiveRoleConfig({
    required this.cardId,
    this.enabled = false,
    this.quietUntilMs = 0,
    this.quietNights = false,
    this.dailyCap = 2,
    this.unreadBackoffLimit = 2,
    this.consecutiveUnread = 0,
    this.sentTodayCount = 0,
    this.pausedForUnread = false,
    this.nextWakeAtMs,
    this.lastProactiveAtMs,
  });

  final String cardId;
  final bool enabled;
  final int quietUntilMs;
  final bool quietNights;
  final int dailyCap;
  final int unreadBackoffLimit;
  final int consecutiveUnread;
  final int sentTodayCount;
  final bool pausedForUnread;
  final int? nextWakeAtMs;
  final int? lastProactiveAtMs;

  LunaProactiveRoleConfig copyWith({
    bool? enabled,
    int? dailyCap,
    int? unreadBackoffLimit,
    int? consecutiveUnread,
    int? sentTodayCount,
    bool? pausedForUnread,
    int? nextWakeAtMs,
    bool clearNextWake = false,
    int? lastProactiveAtMs,
  }) {
    return LunaProactiveRoleConfig(
      cardId: cardId,
      enabled: enabled ?? this.enabled,
      quietUntilMs: quietUntilMs,
      quietNights: quietNights,
      dailyCap: dailyCap ?? this.dailyCap,
      unreadBackoffLimit: unreadBackoffLimit ?? this.unreadBackoffLimit,
      consecutiveUnread: consecutiveUnread ?? this.consecutiveUnread,
      sentTodayCount: sentTodayCount ?? this.sentTodayCount,
      pausedForUnread: pausedForUnread ?? this.pausedForUnread,
      nextWakeAtMs: clearNextWake ? null : (nextWakeAtMs ?? this.nextWakeAtMs),
      lastProactiveAtMs: lastProactiveAtMs ?? this.lastProactiveAtMs,
    );
  }
}

abstract final class _LunaChatBridge {
  static final ValueNotifier<List<LunaProactiveRoleConfig>> proactiveConfigs =
      ValueNotifier<List<LunaProactiveRoleConfig>>(
        const <LunaProactiveRoleConfig>[],
      );
  static final Map<String, LunaProactiveRoleConfig> _fallbackProactive =
      <String, LunaProactiveRoleConfig>{};

  static LunaProactiveRoleConfig _fromProactiveDto(
    rust_proactive.ProactiveRoleConfigDto dto,
  ) => LunaProactiveRoleConfig(
    cardId: dto.cardId,
    enabled: dto.enabled,
    quietUntilMs: dto.quietUntilMs.toInt(),
    quietNights: dto.quietNights,
    dailyCap: dto.dailyCap,
    unreadBackoffLimit: dto.unreadBackoffLimit,
    consecutiveUnread: dto.consecutiveUnread,
    sentTodayCount: dto.sentTodayCount,
    pausedForUnread: dto.pausedForUnread,
    nextWakeAtMs: dto.nextWakeAtMs?.toInt(),
    lastProactiveAtMs: dto.lastProactiveAtMs?.toInt(),
  );

  static LunaProactiveRoleConfig proactiveConfigFor(String cardId) {
    for (final cfg in proactiveConfigs.value) {
      if (cfg.cardId == cardId) return cfg;
    }
    return _fallbackProactive[cardId] ??
        LunaProactiveRoleConfig(cardId: cardId, enabled: false);
  }

  static Future<List<LunaProactiveRoleConfig>> loadProactiveConfigs() async {
    await LunaRustBridge.ensureInitialized();
    if (LunaRustBridge._modelApiReady && LunaRustBridge.hasMemoryStorage) {
      try {
        final now = DateTime.now();
        final list = await rust_proactive.listProactiveRoleConfigs(
          nowMs: now.millisecondsSinceEpoch,
          localOffsetMinutes: now.timeZoneOffset.inMinutes,
        );
        final mapped = [for (final item in list) _fromProactiveDto(item)];
        proactiveConfigs.value = List<LunaProactiveRoleConfig>.unmodifiable(
          mapped,
        );
        return proactiveConfigs.value;
      } on NoSuchMethodError {
        // Headless mock API tests may omit proactive bindings.
      }
    }
    final cards = _LunaProfileBridge.personaLibrary.value.cards;
    final result = <LunaProactiveRoleConfig>[
      for (final card in cards)
        _fallbackProactive[card.id] ??
            LunaProactiveRoleConfig(cardId: card.id, enabled: false),
    ];
    proactiveConfigs.value = List<LunaProactiveRoleConfig>.unmodifiable(result);
    return proactiveConfigs.value;
  }

  static Future<LunaProactiveRoleConfig> setRoleQuiet(
    String cardId,
    int untilMs,
    bool nights,
  ) async {
    final now = DateTime.now();
    final config = await rust_proactive.setRoleQuiet(
      cardId: cardId,
      untilMs: untilMs,
      nights: nights,
      nowMs: now.millisecondsSinceEpoch,
      localOffsetMinutes: now.timeZoneOffset.inMinutes,
    );
    await loadProactiveConfigs();
    return _fromProactiveDto(config);
  }

  static Future<LunaProactiveRoleConfig> setRoleProactiveEnabled(
    String cardId,
    bool enabled,
  ) async {
    await LunaRustBridge.ensureInitialized();
    _LunaProfileBridge._requireCard(cardId);
    if (LunaRustBridge._modelApiReady && LunaRustBridge.hasMemoryStorage) {
      final now = DateTime.now();
      final updated = _fromProactiveDto(
        await rust_proactive.setRoleProactiveEnabled(
          cardId: cardId,
          enabled: enabled,
          nowMs: now.millisecondsSinceEpoch,
          localOffsetMinutes: now.timeZoneOffset.inMinutes,
        ),
      );
      await loadProactiveConfigs();
      return updated;
    }
    final prev = proactiveConfigFor(cardId);
    final next = prev.copyWith(enabled: enabled, clearNextWake: !enabled);
    _fallbackProactive[cardId] = next;
    await loadProactiveConfigs();
    return next;
  }

  static Future<int?> recordUserMessageActivity({
    required String cardId,
    required String conversationId,
    required DateTime sentAt,
  }) async {
    final nextWake = await rust_proactive.recordUserMessageActivity(
      cardId: cardId,
      conversationId: conversationId,
      nowMs: sentAt.millisecondsSinceEpoch,
      localOffsetMinutes: sentAt.timeZoneOffset.inMinutes,
    );
    return nextWake?.toInt();
  }

  static Future<List<rust_proactive.BackgroundInboxEventDto>>
  listPendingBackgroundInboxEvents() async {
    if (LunaRustBridge.listInboxEventsOverrideForTest case final override?) {
      return override();
    }
    if (!LunaRustBridge.hasMemoryStorage) {
      return const <rust_proactive.BackgroundInboxEventDto>[];
    }
    try {
      return await rust_proactive.listPendingInboxEvents();
    } on NoSuchMethodError {
      return const <rust_proactive.BackgroundInboxEventDto>[];
    } on UnimplementedError {
      return const <rust_proactive.BackgroundInboxEventDto>[];
    }
  }

  static Future<void> ackBackgroundInboxEvents(List<String> eventIds) async {
    if (eventIds.isEmpty) return;
    if (LunaRustBridge.ackInboxEventsOverrideForTest case final override?) {
      await override(eventIds);
      return;
    }
    if (!LunaRustBridge.hasMemoryStorage) return;
    try {
      await rust_proactive.ackInboxEvents(eventIds: eventIds);
    } on NoSuchMethodError {
      // Headless mock API tests may omit proactive bindings.
    } on UnimplementedError {
      // Ignore in partial mocks.
    }
  }

  static Future<List<rust_proactive.DetachedJobStatusDto>>
  listRustActiveDetachedJobs() async {
    if (LunaRustBridge.listActiveDetachedJobsOverrideForTest
        case final override?) {
      return override();
    }
    if (!LunaRustBridge.hasMemoryStorage) {
      return const <rust_proactive.DetachedJobStatusDto>[];
    }
    try {
      return await rust_proactive.listActiveDetachedJobs();
    } on NoSuchMethodError {
      return const <rust_proactive.DetachedJobStatusDto>[];
    } on UnimplementedError {
      return const <rust_proactive.DetachedJobStatusDto>[];
    }
  }

  static Future<rust_proactive.DetachedJobStatusDto?> getRustDetachedJobStatus(
    String jobId,
  ) async {
    if (LunaRustBridge.getDetachedJobStatusOverrideForTest
        case final override?) {
      return override(jobId);
    }
    if (!LunaRustBridge.hasMemoryStorage) return null;
    try {
      return await rust_proactive.getDetachedJobStatus(jobId: jobId);
    } on NoSuchMethodError {
      return null;
    } on UnimplementedError {
      return null;
    }
  }

  static Future<GeneratedImageResultDto?> generateImage({
    required String cardId,
    required String prompt,
    required bool isGif,
    ChatImageInput? referenceImage,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (!LunaRustBridge._initialized ||
        !_LunaModelBridge.isImageProviderReadyFor(cardId)) {
      return null;
    }
    return generateLunaImage(
      cardId: cardId,
      prompt: prompt,
      isGif: isGif,
      referenceImage: referenceImage,
      apiKeyOverride: null,
    );
  }

  /// Sends a live chat completion through Rust with active CharacterCard,
  /// ReasoningEffort, optional silent compacted memory, and segmented replies.
  static Future<ChatReplyResultDto?> sendLiveChatMessage({
    required List<ChatTurnInput> messages,
    required String conversationId,
    required int retainedStart,
    required String cardId,
    required int? requestId,
    required ChatInteractionContextDto interactionContext,
    ChatTimeContextDto? timeContext,
    String? systemPromptOverride,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (!LunaRustBridge._initialized ||
        !_LunaModelBridge.isLiveProviderReadyFor(cardId)) {
      return null;
    }
    final result = await sendChatCompletion(
      messages: messages,
      conversationId: conversationId,
      retainedStart: retainedStart,
      interactionContext: interactionContext,
      cardId: cardId,
      requestId: requestId,
      systemPromptOverride: systemPromptOverride,
      apiKeyOverride: null,
      localTime: formatDeviceLocalTime(DateTime.now()),
      timeContext: timeContext,
    );
    if (result.memoryUnavailable) {
      LunaDiagnostics.record(LunaEvent.memoryRecallFailed);
    }
    return result;
  }

  static String formatDeviceLocalTime(
    DateTime localTime, {
    int? recordedOffsetMinutes,
    bool includeFractionalSeconds = false,
  }) {
    final offset = recordedOffsetMinutes == null
        ? localTime.timeZoneOffset
        : Duration(minutes: recordedOffsetMinutes);
    final sign = offset.isNegative ? '-' : '+';
    final offsetMinutes = offset.inMinutes.abs();
    final hours = (offsetMinutes ~/ Duration.minutesPerHour).toString().padLeft(
      2,
      '0',
    );
    final minutes = (offsetMinutes % Duration.minutesPerHour)
        .toString()
        .padLeft(2, '0');
    final displayTime = recordedOffsetMinutes == null
        ? localTime
        : localTime.toUtc().add(offset);
    final iso = displayTime.toIso8601String();
    final localIso = iso.endsWith('Z') ? iso.substring(0, iso.length - 1) : iso;
    final wallTime = includeFractionalSeconds
        ? localIso
        : localIso.split('.').first;
    return '$wallTime$sign$hours:$minutes';
  }
}
