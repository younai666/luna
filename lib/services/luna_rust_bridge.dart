import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import 'package:luna/services/luna_background_bridge.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_model_keys.dart';
import 'package:luna/services/luna_secure_vault.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/image_generation.dart';
import 'package:luna/src/rust/api/luna_core.dart';
import 'package:luna/src/rust/api/proactive.dart' as rust_proactive;
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_appearance.dart';

/// Lightweight proactive messaging state per character card (mirrors Rust
/// `ProactiveRoleConfigDto` and defaults to `enabled: false` for all roles).
@immutable
class LunaProactiveRoleConfig {
  const LunaProactiveRoleConfig({
    required this.cardId,
    this.enabled = false,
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

/// Bridges Flutter UI interactions with Luna's Rust core (`rust_lib_luna`)
/// over `flutter_rust_bridge` and coordinates Android Keystore
/// secret loading without ever persisting API keys in plaintext.
class LunaRustBridge {
  static final _trailingSlashes = RegExp(r'/+$');
  const LunaRustBridge._();

  static const CharacterCardDto _defaultCharacterCard = CharacterCardDto(
    id: 'luna_default',
    name: 'Luna',
    remarkName: '',
    description: '温柔自然、细腻懂你的深夜陪伴者',
    characterSetting: '',
    openingStatement: '',
    chatStyle: '',
    advancedPrompt: '',
    marks: '',
    avatarPath: '',
    isDefault: true,
    scene: '',
  );

  static const int _fallbackImpressionLimit = 560;

  static bool _initialized = false;
  static bool _memoryStorageReady = false;
  static bool _modelApiReady = false;

  static bool get hasMemoryStorage => _initialized && _memoryStorageReady;

  static bool get hasBackgroundSyncSource =>
      hasMemoryStorage ||
      listInboxEventsOverrideForTest != null ||
      listActiveDetachedJobsOverrideForTest != null;
  static Future<void>? _initInFlight;
  static final Completer<void> _appearanceReady = Completer<void>();
  static String _status = 'uninitialized';

  static const _emptyText = ProviderConfigDto(
    protocol: ApiProtocol.openAiCompatible,
    baseUrl: 'https://api.openai.com/v1',
    primaryModel: '',
    models: <ModelCatalogEntry>[],
    hasApiKey: false,
    apiKeyPreview: '',
    contextLength: 262144,
    contextThreshold: 209715,
    reasoningEffort: ReasoningEffort.off,
  );
  static final _textModels = <String, ValueNotifier<ProviderConfigDto>>{};
  static ValueNotifier<ProviderConfigDto> textModelFor(String cardId) =>
      _textModels.putIfAbsent(
        cardId,
        () => ValueNotifier(
          _modelApiReady ? loadProviderConfig(cardId: cardId) : _emptyText,
        ),
      );
  static ValueNotifier<ProviderConfigDto> get providerConfig =>
      textModelFor(activeCharacterCard.id);

  static final ValueNotifier<PersonaLibraryDto> personaLibrary =
      ValueNotifier<PersonaLibraryDto>(
        const PersonaLibraryDto(
          activeCardId: 'luna_default',
          cards: <CharacterCardDto>[_defaultCharacterCard],
        ),
      );

  static String get defaultCharacterCardId => personaLibrary.value.cards
      .firstWhere((card) => card.isDefault, orElse: () => _defaultCharacterCard)
      .id;

  static final ValueNotifier<AppearanceConfigDto> appearanceConfig =
      ValueNotifier<AppearanceConfigDto>(lunaDefaultAppearance);

  static const _emptyImage = ImageProviderConfigDto(
    protocol: ImageApiProtocol.openAiImages,
    baseUrl: 'https://api.openai.com/v1',
    primaryModel: '',
    models: <ModelCatalogEntry>[],
    quality: ImageQuality.auto,
    hasApiKey: false,
    apiKeyPreview: '',
    inheritsTextApiKey: false,
  );
  static final _imageModels = <String, ValueNotifier<ImageProviderConfigDto>>{};
  static ValueNotifier<ImageProviderConfigDto> imageModelFor(String cardId) =>
      _imageModels.putIfAbsent(
        cardId,
        () => ValueNotifier(
          _modelApiReady
              ? loadImageProviderConfig(cardId: cardId)
              : _emptyImage,
        ),
      );

  static final _connectionTests =
      <String, ValueNotifier<ConnectionTestResultDto?>>{};
  static ValueNotifier<ConnectionTestResultDto?> connectionTestFor(
    String cardId,
  ) => _connectionTests.putIfAbsent(cardId, () => ValueNotifier(null));

  static final ValueNotifier<List<LunaProactiveRoleConfig>> proactiveConfigs =
      ValueNotifier<List<LunaProactiveRoleConfig>>(
        const <LunaProactiveRoleConfig>[],
      );
  static final Map<String, LunaProactiveRoleConfig> _fallbackProactive =
      <String, LunaProactiveRoleConfig>{};

  @visibleForTesting
  static Future<SceneDraftResultDto> Function(SceneDraftRequestDto request)?
  sceneWriterOverrideForTest;

  @visibleForTesting
  static Future<List<rust_proactive.BackgroundInboxEventDto>> Function()?
  listInboxEventsOverrideForTest;

  @visibleForTesting
  static Future<void> Function(List<String> eventIds)?
  ackInboxEventsOverrideForTest;

  @visibleForTesting
  static Future<List<rust_proactive.DetachedJobStatusDto>> Function()?
  listActiveDetachedJobsOverrideForTest;

  @visibleForTesting
  static Future<rust_proactive.DetachedJobStatusDto?> Function(String jobId)?
  getDetachedJobStatusOverrideForTest;

  @visibleForTesting
  static void resetProactiveTestOverrides() {
    sceneWriterOverrideForTest = null;
    listInboxEventsOverrideForTest = null;
    ackInboxEventsOverrideForTest = null;
    listActiveDetachedJobsOverrideForTest = null;
    getDetachedJobStatusOverrideForTest = null;
    _fallbackProactive.clear();
    proactiveConfigs.value = const <LunaProactiveRoleConfig>[];
  }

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
        ),
      );

  static final Map<String, CharacterMemoryVaultDto> _fallbackMemoryVaults =
      <String, CharacterMemoryVaultDto>{};
  static final _memoryRequests = <String, Set<int>>{};
  static Future<void> Function(String cardId)? syncHistoryBeforeMemoryRefresh;

  static final _textModelKeys = _createKeyStore(LunaModelKeyScope.text);
  static final _imageModelKeys = _createKeyStore(LunaModelKeyScope.image);
  static final _fallbackSlots = <(String, LunaModelKeyScope), String?>{};
  static Future<void>? _roleWrites;

  static LunaModelKeyStore _createKeyStore(LunaModelKeyScope scope) =>
      LunaModelKeyStore(
        scope,
        onPoolChanged: (ids, keys, legacy) {
          if (_modelApiReady) {
            setRuntimeModelKeys(
              image: scope == LunaModelKeyScope.image,
              slotIds: ids,
              secrets: keys,
              legacySlot: legacy,
            );
          }
        },
      );

  static LunaModelKeyStore modelKeyPool(LunaModelKeyScope scope) =>
      scope == LunaModelKeyScope.image ? _imageModelKeys : _textModelKeys;

  static Future<T> _writeRole<T>(Future<T> Function() write) {
    final pending = _roleWrites;
    final operation = pending == null
        ? Future.sync(write)
        : pending.then((_) => write());
    late final Future<void> tail;
    void release() {
      if (identical(_roleWrites, tail)) _roleWrites = null;
    }

    tail = operation.then<void>(
      (_) => release(),
      onError: (Object _, StackTrace _) => release(),
    );
    _roleWrites = tail;
    return operation;
  }

  static String? _keySlot(LunaModelKeyScope scope, String cardId) {
    if (_modelApiReady) {
      return loadModelKeySlot(
        cardId: cardId,
        image: scope == LunaModelKeyScope.image,
      );
    }
    final key = (cardId, scope);
    return _fallbackSlots.containsKey(key)
        ? _fallbackSlots[key]
        : modelKeyPool(scope).legacySlot;
  }

  static LunaModelKeySelection? modelKeySelection(
    LunaModelKeyScope scope,
    String cardId,
  ) => modelKeyPool(scope).selectionFor(_keySlot(scope, cardId));

  static Future<void> loadModelKeys(LunaModelKeyScope scope) async {
    await ensureInitialized();
    final store = modelKeyPool(scope);
    if (store.isLoaded) return;
    try {
      await store.load();
      for (final card in personaLibrary.value.cards) {
        _refreshModels(card.id);
      }
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.vaultFailed);
      rethrow;
    }
  }

  static Future<void> saveModelKey(
    LunaModelKeyScope scope,
    String cardId,
    String key,
  ) => _writeRole(() async {
    await loadModelKeys(scope);
    _requireCard(cardId);
    final slot = await modelKeyPool(scope).add(key);
    await _bindModelKey(scope, cardId, slot);
  });

  static Future<void> selectModelKey(
    LunaModelKeyScope scope,
    String cardId,
    String? slot,
  ) => _writeRole(() async {
    await loadModelKeys(scope);
    _requireCard(cardId);
    await _bindModelKey(scope, cardId, slot);
  });

  static Future<void> removeModelKey(
    LunaModelKeyScope scope,
    String cardId,
    String slot,
  ) => _writeRole(() async {
    await loadModelKeys(scope);
    _requireCard(cardId);
    final store = modelKeyPool(scope);
    if (personaLibrary.value.cards.any(
      (card) => card.id != cardId && _keySlot(scope, card.id) == slot,
    )) {
      throw StateError('其他角色仍在使用此密钥');
    }
    final wasSelected = _keySlot(scope, cardId) == slot;
    await store.remove(slot);
    if (wasSelected) {
      try {
        await _bindModelKey(scope, cardId, null);
      } finally {
        _refreshModels(cardId);
      }
    }
  });

  static Future<String?> _prepareModelKey(
    LunaModelKeyScope scope,
    String? raw,
  ) async {
    final key = raw?.trim();
    if (key == null || key.isEmpty) return null;
    await loadModelKeys(scope);
    return modelKeyPool(scope).add(key);
  }

  static Future<void> _bindModelKey(
    LunaModelKeyScope scope,
    String cardId,
    String? slot,
  ) async {
    if (_modelApiReady) {
      await bindModelKeySlot(
        cardId: cardId,
        image: scope == LunaModelKeyScope.image,
        slotId: slot,
      );
      _refreshModels(cardId);
    } else {
      _fallbackSlots[(cardId, scope)] = slot;
      _applyFallbackKey(cardId, scope);
    }
    if (scope == LunaModelKeyScope.text) connectionTestFor(cardId).value = null;
    modelKeyPool(scope).bindingChanged();
  }

  static void _requireCard(String cardId) {
    if (characterCard(cardId) == null) throw StateError('未找到对应的角色卡');
  }

  static void _refreshModels(String cardId) {
    if (!_modelApiReady || characterCard(cardId) == null) return;
    _textModels[cardId]?.value = loadProviderConfig(cardId: cardId);
    _imageModels[cardId]?.value = loadImageProviderConfig(cardId: cardId);
  }

  static void _applyFallbackKey(String cardId, LunaModelKeyScope scope) {
    final selection = modelKeySelection(scope, cardId);
    final index = selection?.activeIndex;
    final preview = index == null ? '' : selection!.previews[index];
    final isText = scope == LunaModelKeyScope.text;
    final text = textModelFor(cardId);
    final current = text.value;
    if (isText) {
      text.value = ProviderConfigDto(
        protocol: current.protocol,
        baseUrl: current.baseUrl,
        primaryModel: current.primaryModel,
        models: current.models,
        hasApiKey: index != null,
        apiKeyPreview: preview,
        contextLength: current.contextLength,
        contextThreshold: current.contextThreshold,
        reasoningEffort: current.reasoningEffort,
      );
    }
    final image = imageModelFor(cardId);
    final imageConfig = image.value;
    final dedicated = isText
        ? imageConfig.hasApiKey && !imageConfig.inheritsTextApiKey
        : index != null;
    final inherits =
        !dedicated &&
        text.value.hasApiKey &&
        _sameProviderOrigin(text.value.baseUrl, imageConfig.baseUrl);
    image.value = ImageProviderConfigDto(
      protocol: imageConfig.protocol,
      baseUrl: imageConfig.baseUrl,
      primaryModel: imageConfig.primaryModel,
      models: imageConfig.models,
      quality: imageConfig.quality,
      hasApiKey: dedicated || inherits,
      apiKeyPreview: dedicated
          ? (isText ? imageConfig.apiKeyPreview : preview)
          : (inherits ? text.value.apiKeyPreview : ''),
      inheritsTextApiKey: inherits,
    );
  }

  static bool _sameProviderOrigin(String left, String right) {
    final a = Uri.tryParse(left);
    final b = Uri.tryParse(right);
    return a != null &&
        b != null &&
        a.scheme == b.scheme &&
        a.host == b.host &&
        a.port == b.port;
  }

  static bool get isInitialized => _initialized;
  static String get status => _status;

  static CharacterCardDto get activeCharacterCard {
    final PersonaLibraryDto lib = personaLibrary.value;
    for (final CharacterCardDto c in lib.cards) {
      if (c.id == lib.activeCardId) return c;
    }
    return lib.cards.isNotEmpty ? lib.cards.first : _defaultCharacterCard;
  }

  /// Display name shown in the chat top Liquid Glass pill (`remarkName` when set,
  /// otherwise the character's `name`).
  static String get activeDisplayName => displayNameFor(null);

  static String displayNameFor(String? cardId) {
    final card = cardId == null ? activeCharacterCard : characterCard(cardId);
    return card?.displayName ?? 'Luna';
  }

  static bool isLiveProviderReadyFor(String cardId) {
    if (characterCard(cardId) == null) return false;
    final cfg = textModelFor(cardId).value;
    if (cfg.primaryModel.trim().isEmpty) return false;
    final EndpointValidationDto check = validateEndpoint(
      protocol: cfg.protocol,
      rawBaseUrl: cfg.baseUrl,
    );
    return check.isValid;
  }

  static bool isImageProviderReadyFor(String cardId) {
    if (characterCard(cardId) == null) return false;
    final cfg = imageModelFor(cardId).value;
    if (cfg.primaryModel.trim().isEmpty) return false;
    final EndpointValidationDto check = validateImageEndpoint(
      protocol: cfg.protocol,
      rawBaseUrl: cfg.baseUrl,
    );
    return check.isValid;
  }

  @visibleForTesting
  static VoidCallback useMockMemoryApi(RustLibApi api) {
    RustLib.initMock(api: api);
    _initialized = true;
    _memoryStorageReady = true;
    return () {
      _memoryStorageReady = false;
      _initialized = false;
      RustLib.dispose();
    };
  }

  static Future<void> ensureInitialized() {
    if (_initialized || _status == 'unavailable') return Future<void>.value();
    return _initInFlight ??= _performInit();
  }

  static Future<void> ensureAppearanceReady() {
    unawaited(ensureInitialized());
    return _appearanceReady.future;
  }

  static Future<void> _performInit() async {
    try {
      await RustLib.init();
      final storageDir = await LunaSecureVault.getStorageDir();
      if (storageDir != null) {
        await initStorage(dataDir: storageDir);
        _memoryStorageReady = true;
      }
      _modelApiReady = true;
      final secrets = (
        _readVault(_textModelKeys),
        _readVault(_imageModelKeys),
      ).wait;
      appearanceConfig.value = loadAppearanceConfig();
      personaLibrary.value = loadPersonaLibrary();
      _appearanceReady.complete();

      await secrets;
      for (final card in personaLibrary.value.cards) {
        _refreshModels(card.id);
      }
      _status = engineStatus();
      _initialized = true;
      if (_memoryStorageReady) {
        unawaited(_finishPendingCardDeletions());
        unawaited(loadProactiveConfigs());
        unawaited(LunaBackgroundBridge.syncAllProactiveSchedules());
      }
      unawaited(_refreshActiveMemory());
      LunaDiagnostics.record(LunaEvent.engineReady);
    } catch (_) {
      _modelApiReady = false;
      _status = 'unavailable';
      LunaDiagnostics.record(LunaEvent.engineFailed);
    } finally {
      if (!_appearanceReady.isCompleted) _appearanceReady.complete();
      _initInFlight = null;
    }
  }

  static Future<void> _readVault(LunaModelKeyStore store) async {
    try {
      await store.load();
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.vaultFailed);
    }
  }

  static Future<void> _refreshActiveMemory() async {
    try {
      await loadMemoryVault();
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.memoryFailed);
    }
  }

  static Future<void> _finishPendingCardDeletions() async {
    try {
      await finishPendingCharacterDeletions();
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.memoryFailed);
    }
  }

  static int? beginRequest() => _initialized ? startLunaRequest() : null;

  static void cancelRequest(int? id) {
    if (id != null) cancelLunaRequest(id: id);
  }

  static int? beginMemoryRequest(String cardId) {
    final request = beginRequest();
    if (request != null) {
      (_memoryRequests[cardId] ??= {}).add(request);
    }
    return request;
  }

  static void finishMemoryRequest(String cardId, int request) {
    final active = _memoryRequests[cardId];
    if (active == null || !active.remove(request)) return;
    if (active.isEmpty) _memoryRequests.remove(cardId);
    cancelRequest(request);
  }

  static void cancelMemoryMaintenance({String? cardId}) {
    for (final id
        in cardId == null ? _memoryRequests.keys.toList() : [cardId]) {
      for (final request in _memoryRequests.remove(id) ?? const <int>{}) {
        cancelRequest(request);
      }
    }
  }

  static CharacterCardDto? characterCard(String id) {
    for (final card in personaLibrary.value.cards) {
      if (card.id == id) return card;
    }
    return null;
  }

  static String protocolDefaultBaseUrl(ApiProtocol protocol) {
    if (_modelApiReady) {
      return defaultBaseUrlForProtocol(protocol: protocol);
    }
    switch (protocol) {
      case ApiProtocol.openAiCompatible:
        return 'https://api.openai.com/v1';
      case ApiProtocol.anthropic:
        return 'https://api.anthropic.com/v1';
      case ApiProtocol.gemini:
        return 'https://generativelanguage.googleapis.com/v1beta';
    }
  }

  static String protocolLabel(ApiProtocol protocol) {
    switch (protocol) {
      case ApiProtocol.openAiCompatible:
        return 'OpenAI 兼容';
      case ApiProtocol.anthropic:
        return 'Anthropic';
      case ApiProtocol.gemini:
        return 'Gemini';
    }
  }

  static String reasoningEffortLabel(ReasoningEffort effort) {
    switch (effort) {
      case ReasoningEffort.off:
        return 'off';
      case ReasoningEffort.low:
        return 'low';
      case ReasoningEffort.medium:
        return 'medium';
      case ReasoningEffort.high:
        return 'high';
      case ReasoningEffort.xHigh:
        return 'xhigh';
      case ReasoningEffort.max:
        return 'max';
    }
  }

  static EndpointValidationDto validateEndpoint({
    required ApiProtocol protocol,
    required String rawBaseUrl,
  }) {
    return _modelApiReady
        ? normalizeAndValidateEndpoint(protocol: protocol, rawBaseUrl: rawBaseUrl)
        : _fallbackValidateEndpoint(protocol, rawBaseUrl);
  }

  /// Persists non-sensitive provider configuration in Rust and (if provided)
  /// encrypts the new API key inside Android Keystore + zeroized Rust memory.
  static Future<ProviderConfigDto> saveCustomizeConfig({
    required String cardId,
    required ApiProtocol protocol,
    required String baseUrl,
    required String primaryModel,
    required List<ModelCatalogEntry> models,
    int? contextLength,
    int? contextThreshold,
    ReasoningEffort? reasoningEffort,
    String? newApiKey,
  }) => _writeRole(() async {
    await ensureInitialized();
    _requireCard(cardId);
    final provider = textModelFor(cardId);

    final ProviderConfigDto prev = provider.value;
    final int effectiveCtxLen = (contextLength ?? prev.contextLength).clamp(
      4096,
      4194304,
    );
    final int effectiveThreshold = (contextThreshold ?? prev.contextThreshold)
        .clamp(1024, effectiveCtxLen);
    final ReasoningEffort effectiveEffort =
        reasoningEffort ?? prev.reasoningEffort;
    final check = validateEndpoint(
      protocol: protocol,
      rawBaseUrl: baseUrl.trim().isEmpty
          ? protocolDefaultBaseUrl(protocol)
          : baseUrl,
    );
    if (!check.isValid) throw StateError(check.errorMessage);

    const scope = LunaModelKeyScope.text;
    final slot = await _prepareModelKey(scope, newApiKey);
    if (_initialized) {
      provider.value = await saveProviderConfig(
        keySlot: slot,
        cardId: cardId,
        protocol: protocol,
        baseUrl: check.normalizedBaseUrl,
        primaryModel: primaryModel,
        models: models,
        contextLength: effectiveCtxLen,
        contextThreshold: effectiveThreshold,
        reasoningEffort: effectiveEffort,
      );
    } else {
      provider.value = ProviderConfigDto(
        protocol: protocol,
        baseUrl: check.normalizedBaseUrl,
        primaryModel: primaryModel.trim(),
        models: List<ModelCatalogEntry>.unmodifiable(models),
        hasApiKey: prev.hasApiKey,
        apiKeyPreview: prev.apiKeyPreview,
        contextLength: effectiveCtxLen,
        contextThreshold: effectiveThreshold,
        reasoningEffort: effectiveEffort,
      );
    }
    if (_modelApiReady) {
      _refreshModels(cardId);
    } else {
      _applyFallbackKey(cardId, LunaModelKeyScope.image);
    }
    if (slot != null) {
      if (_modelApiReady) {
        connectionTestFor(cardId).value = null;
        modelKeyPool(scope).bindingChanged();
      } else {
        await _bindModelKey(scope, cardId, slot);
      }
    }
    return provider.value;
  });

  /// Adds a manual model entry into the persisted catalog.
  static Future<ProviderConfigDto> addManualCatalogModel({
    required String cardId,
    required String modelId,
    bool setAsPrimary = false,
  }) async {
    await ensureInitialized();
    final provider = textModelFor(cardId);
    final String clean = modelId.trim();
    if (clean.isEmpty) {
      throw Exception('模型 ID 不能为空');
    }
    if (_initialized) {
      final ProviderConfigDto next = await addManualModel(
        cardId: cardId,
        modelId: clean,
        setAsPrimary: setAsPrimary,
      );
      provider.value = next;
      return next;
    }
    final ProviderConfigDto prev = provider.value;
    final List<ModelCatalogEntry> updated = <ModelCatalogEntry>[
      if (!prev.models.any((ModelCatalogEntry m) => m.id == clean))
        ModelCatalogEntry(
          id: clean,
          displayName: clean,
          ownedBy: '手动添加',
          isManual: true,
        ),
      ...prev.models,
    ];
    final ProviderConfigDto next = ProviderConfigDto(
      protocol: prev.protocol,
      baseUrl: prev.baseUrl,
      primaryModel: (setAsPrimary || prev.primaryModel.isEmpty)
          ? clean
          : prev.primaryModel,
      models: List<ModelCatalogEntry>.unmodifiable(updated),
      hasApiKey: prev.hasApiKey,
      apiKeyPreview: prev.apiKeyPreview,
      contextLength: prev.contextLength,
      contextThreshold: prev.contextThreshold,
      reasoningEffort: prev.reasoningEffort,
    );
    provider.value = next;
    return next;
  }

  /// Removes a model entry from the catalog.
  static Future<ProviderConfigDto> deleteCatalogModel(
    String cardId,
    String modelId,
  ) async {
    await ensureInitialized();
    final provider = textModelFor(cardId);
    if (_initialized) {
      final ProviderConfigDto next = await removeCatalogModel(
        cardId: cardId,
        modelId: modelId,
      );
      provider.value = next;
      return next;
    }
    final ProviderConfigDto prev = provider.value;
    final List<ModelCatalogEntry> remaining = prev.models
        .where((ModelCatalogEntry m) => m.id != modelId)
        .toList(growable: false);
    final ProviderConfigDto next = ProviderConfigDto(
      protocol: prev.protocol,
      baseUrl: prev.baseUrl,
      primaryModel: prev.primaryModel == modelId ? '' : prev.primaryModel,
      models: remaining,
      hasApiKey: prev.hasApiKey,
      apiKeyPreview: prev.apiKeyPreview,
      contextLength: prev.contextLength,
      contextThreshold: prev.contextThreshold,
      reasoningEffort: prev.reasoningEffort,
    );
    provider.value = next;
    return next;
  }

  /// Fetches live models through Rust's TLS-hardened HTTP engine.
  static Future<FetchModelsResultDto> fetchModels({
    required String cardId,
    required ApiProtocol protocol,
    required String baseUrl,
    String? apiKeyOverride,
  }) async {
    await ensureInitialized();
    final provider = textModelFor(cardId);
    if (!_initialized) {
      return FetchModelsResultDto(
        ok: false,
        statusCode: 0,
        latencyMs: 0,
        fetchedCount: 0,
        models: provider.value.models,
        primaryModel: provider.value.primaryModel,
        message: 'Rust 核心尚未就绪，请在 Android 设备上运行以拉取实时模型列表',
      );
    }
    final FetchModelsResultDto result = await fetchRemoteModels(
      cardId: cardId,
      protocol: protocol,
      baseUrl: baseUrl,
      apiKeyOverride:
          (apiKeyOverride != null && apiKeyOverride.trim().isNotEmpty)
          ? apiKeyOverride.trim()
          : null,
    );
    if (result.ok) {
      _refreshModels(cardId);
    }
    return result;
  }

  /// Runs a live connectivity & auth probe through Rust core.
  static Future<ConnectionTestResultDto> testConnection({
    required String cardId,
    required ApiProtocol protocol,
    required String baseUrl,
    required String primaryModel,
    String? apiKeyOverride,
  }) async {
    await ensureInitialized();
    if (!_initialized) {
      final ConnectionTestResultDto unavailable = ConnectionTestResultDto(
        ok: false,
        statusCode: 0,
        latencyMs: 0,
        probedEndpoint: baseUrl,
        message: 'Rust 网络引擎未加载',
        detail: '当前环境未挂载原生动态库，请在 Android 模拟器或真机中测试连接',
      );
      connectionTestFor(cardId).value = unavailable;
      return unavailable;
    }
    final ConnectionTestResultDto result = await testProviderConnection(
      cardId: cardId,
      protocol: protocol,
      baseUrl: baseUrl,
      primaryModel: primaryModel,
      apiKeyOverride:
          (apiKeyOverride != null && apiKeyOverride.trim().isNotEmpty)
          ? apiKeyOverride.trim()
          : null,
    );
    connectionTestFor(cardId).value = result;
    return result;
  }

  /// Creates or updates a structured Operit-inspired roleplay character card.
  static Future<PersonaLibraryDto> saveCharacterCardEntry(
    CharacterCardDto card, {
    bool setActive = true,
    bool existingOnly = false,
  }) => _writeRole(() async {
    await ensureInitialized();
    if (existingOnly) _requireCard(card.id);
    if (_initialized) {
      final PersonaLibraryDto lib = await saveCharacterCard(
        card: card,
        setActive: setActive,
      );
      personaLibrary.value = lib;
      await _refreshActiveMemory();
      return lib;
    }
    // Headless test fallback
    final PersonaLibraryDto prev = personaLibrary.value;
    final String id = card.id.trim().isEmpty
        ? 'card_${prev.cards.length + 1}'
        : card.id.trim();
    final String name = card.name.trim().isEmpty ? 'Luna' : card.name.trim();
    final CharacterCardDto clean = CharacterCardDto(
      id: id,
      name: name,
      remarkName: card.remarkName.trim(),
      description: card.description.trim(),
      characterSetting: card.characterSetting.trim(),
      openingStatement: card.openingStatement.trim(),
      chatStyle: card.chatStyle.trim(),
      advancedPrompt: card.advancedPrompt.trim(),
      marks: card.marks.trim(),
      avatarPath: card.avatarPath.trim(),
      isDefault: card.isDefault,
      scene: card.scene.trim(),
    );
    final List<CharacterCardDto> nextCards = <CharacterCardDto>[];
    bool replaced = false;
    for (final CharacterCardDto item in prev.cards) {
      if (item.id == id) {
        nextCards.add(clean);
        replaced = true;
      } else {
        nextCards.add(item);
      }
    }
    if (!replaced) {
      final template = prev.activeCardId;
      for (final scope in LunaModelKeyScope.values) {
        _fallbackSlots[(id, scope)] = _keySlot(scope, template);
      }
      textModelFor(id).value = textModelFor(template).value;
      imageModelFor(id).value = imageModelFor(template).value;
      nextCards.add(clean);
    }
    final String nextActiveId = setActive ? id : prev.activeCardId;
    final PersonaLibraryDto nextLib = PersonaLibraryDto(
      activeCardId: nextActiveId,
      cards: List<CharacterCardDto>.unmodifiable(nextCards),
    );
    return _publishFallbackPersona(nextLib);
  });

  /// Switches active roleplay character card.
  static Future<PersonaLibraryDto> selectCharacterCard(String cardId) =>
      _writeRole(() async {
        await ensureInitialized();
        if (_initialized) {
          final PersonaLibraryDto lib = await selectActiveCharacterCard(
            cardId: cardId,
          );
          personaLibrary.value = lib;
          await _refreshActiveMemory();
          return lib;
        }
        final PersonaLibraryDto prev = personaLibrary.value;
        if (!prev.cards.any((CharacterCardDto c) => c.id == cardId)) {
          return prev;
        }
        final PersonaLibraryDto nextLib = PersonaLibraryDto(
          activeCardId: cardId,
          cards: prev.cards,
        );
        return _publishFallbackPersona(nextLib);
      });

  /// Creates a new character card with a unique display name and returns it.
  static Future<CharacterCardDto> createCharacterCardEntry({
    String? name,
    bool setActive = false,
  }) async {
    final before = personaLibrary.value;
    final beforeIds = {for (final c in before.cards) c.id};
    final index = before.cards.length + 1;
    final library = await saveCharacterCardEntry(
      CharacterCardDto(
        id: '',
        name: (name == null || name.trim().isEmpty) ? '新角色 $index' : name.trim(),
        remarkName: '',
        description: '',
        characterSetting: '',
        openingStatement: '',
        chatStyle: '',
        advancedPrompt: '',
        marks: '',
        avatarPath: '',
        isDefault: false,
        scene: '',
      ),
      setActive: setActive,
    );
    return library.cards.firstWhere(
      (card) => !beforeIds.contains(card.id),
      orElse: () => library.cards.last,
    );
  }

  /// Deletes a non-default character card.
  static Future<PersonaLibraryDto> deleteCharacterCardEntry(String cardId) =>
      _writeRole(() async {
        await ensureInitialized();
        final String? oldAvatarPath = characterCard(cardId)?.avatarPath;
        if (_initialized) {
          if (characterCard(cardId)?.isDefault == false) {
            cancelMemoryMaintenance(cardId: cardId);
          }
          try {
            return await deleteCharacterCard(cardId: cardId);
          } finally {
            // The card and model state are committed before SQLite cleanup.
            final library = loadPersonaLibrary();
            if (!library.cards.any((card) => card.id == cardId)) {
              _forgetCardModels(cardId);
              if (oldAvatarPath != null && oldAvatarPath.isNotEmpty) {
                unawaited(LunaChatStorage.deleteCharacterAvatar(oldAvatarPath));
              }
            }
            personaLibrary.value = library;
            await _refreshActiveMemory();
          }
        }
        final PersonaLibraryDto prev = personaLibrary.value;
        final List<CharacterCardDto> remaining = prev.cards
            .where((CharacterCardDto c) => c.id != cardId || c.isDefault)
            .toList(growable: false);
        final String nextActive =
            remaining.any((c) => c.id == prev.activeCardId)
            ? prev.activeCardId
            : remaining.firstWhere((card) => card.isDefault).id;
        if (remaining.length != prev.cards.length) {
          _fallbackMemoryVaults.remove(cardId);
          _forgetCardModels(cardId);
          if (oldAvatarPath != null && oldAvatarPath.isNotEmpty) {
            unawaited(LunaChatStorage.deleteCharacterAvatar(oldAvatarPath));
          }
        }
        final PersonaLibraryDto nextLib = PersonaLibraryDto(
          activeCardId: nextActive,
          cards: remaining,
        );
        return _publishFallbackPersona(nextLib);
      });

  static void _forgetCardModels(String cardId) {
    _textModels.remove(cardId);
    _imageModels.remove(cardId);
    _connectionTests.remove(cardId);
    _fallbackProactive.remove(cardId);
    _fallbackSlots.removeWhere((key, _) => key.$1 == cardId);
  }

  static String sceneForCard(String cardId) =>
      characterCard(cardId)?.scene ?? '';

  static Future<SceneDraftResultDto> generateSceneDraft({
    String? cardId,
    required String name,
    required String description,
    required String characterSetting,
    required String chatStyle,
    required String currentScene,
    required String userHint,
    String? previousScene,
    int? requestId,
  }) async {
    await ensureInitialized();
    final request = SceneDraftRequestDto(
      cardId: cardId,
      name: name,
      description: description,
      characterSetting: characterSetting,
      chatStyle: chatStyle,
      currentScene: currentScene,
      userHint: userHint,
      previousScene: previousScene,
    );
    if (sceneWriterOverrideForTest case final override?) {
      return override(request);
    }
    if (!_initialized || !_modelApiReady) {
      return const SceneDraftResultDto(
        ok: false,
        sceneText: '',
        errorMessage: '请先配置文本模型后再使用 AI 帮写场景',
        usedModel: '',
      );
    }
    return generateCharacterSceneDraft(
      request: request,
      apiKeyOverride: null,
      requestId: requestId,
    );
  }

  static LunaProactiveRoleConfig _fromProactiveDto(
    rust_proactive.ProactiveRoleConfigDto dto,
  ) => LunaProactiveRoleConfig(
    cardId: dto.cardId,
    enabled: dto.enabled,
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
    await ensureInitialized();
    if (_modelApiReady && hasMemoryStorage) {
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
    final cards = personaLibrary.value.cards;
    final result = <LunaProactiveRoleConfig>[
      for (final card in cards)
        _fallbackProactive[card.id] ??
            LunaProactiveRoleConfig(cardId: card.id, enabled: false),
    ];
    proactiveConfigs.value = List<LunaProactiveRoleConfig>.unmodifiable(result);
    return proactiveConfigs.value;
  }

  static Future<LunaProactiveRoleConfig> setRoleProactiveEnabled(
    String cardId,
    bool enabled,
  ) async {
    await ensureInitialized();
    _requireCard(cardId);
    if (_modelApiReady && hasMemoryStorage) {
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
  }) async {
    if (_modelApiReady && hasMemoryStorage) {
      final now = DateTime.now();
      try {
        final nextWake = await rust_proactive.recordUserMessageActivity(
          cardId: cardId,
          conversationId: conversationId,
          nowMs: now.millisecondsSinceEpoch,
          localOffsetMinutes: now.timeZoneOffset.inMinutes,
        );
        return nextWake?.toInt();
      } catch (_) {
        return proactiveConfigFor(cardId).nextWakeAtMs;
      }
    }
    return proactiveConfigFor(cardId).nextWakeAtMs;
  }

  static Future<List<rust_proactive.BackgroundInboxEventDto>>
  listPendingBackgroundInboxEvents() async {
    if (listInboxEventsOverrideForTest case final override?) {
      return override();
    }
    if (!hasMemoryStorage) {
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
    if (ackInboxEventsOverrideForTest case final override?) {
      await override(eventIds);
      return;
    }
    if (!hasMemoryStorage) return;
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
    if (listActiveDetachedJobsOverrideForTest case final override?) {
      return override();
    }
    if (!hasMemoryStorage) {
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
    if (getDetachedJobStatusOverrideForTest case final override?) {
      return override(jobId);
    }
    if (!hasMemoryStorage) return null;
    try {
      return await rust_proactive.getDetachedJobStatus(jobId: jobId);
    } on NoSuchMethodError {
      return null;
    } on UnimplementedError {
      return null;
    }
  }

  static PersonaLibraryDto _publishFallbackPersona(PersonaLibraryDto nextLib) {
    personaLibrary.value = nextLib;
    final CharacterCardDto active = activeCharacterCard;
    activeCharacterMemory.value = _fallbackMemoryFor(active.id, active.name);
    return nextLib;
  }

  static String imageProtocolDefaultBaseUrl(ImageApiProtocol protocol) {
    switch (protocol) {
      case ImageApiProtocol.openAiImages:
      case ImageApiProtocol.openAiChatImage:
        return 'https://api.openai.com/v1';
      case ImageApiProtocol.geminiImage:
        return 'https://generativelanguage.googleapis.com/v1beta';
    }
  }

  static String imageProtocolShortLabel(ImageApiProtocol protocol) {
    switch (protocol) {
      case ImageApiProtocol.openAiImages:
        return 'OpenAI';
      case ImageApiProtocol.geminiImage:
        return 'Gemini';
      case ImageApiProtocol.openAiChatImage:
        return 'Chat生图';
    }
  }

  static String imageQualityLabel(ImageQuality quality) {
    switch (quality) {
      case ImageQuality.auto:
        return 'auto';
      case ImageQuality.low:
        return 'low';
      case ImageQuality.medium:
        return 'medium';
      case ImageQuality.high:
        return 'high';
    }
  }

  static EndpointValidationDto validateImageEndpoint({
    required ImageApiProtocol protocol,
    required String rawBaseUrl,
  }) {
    if (_modelApiReady) {
      return normalizeAndValidateImageEndpoint(
        protocol: protocol,
        rawBaseUrl: rawBaseUrl,
      );
    }
    final ApiProtocol baseProto = protocol == ImageApiProtocol.geminiImage
        ? ApiProtocol.gemini
        : ApiProtocol.openAiCompatible;
    return _fallbackValidateEndpoint(baseProto, rawBaseUrl, image: protocol);
  }

  static Future<ImageProviderConfigDto> saveImageConfiguration({
    required String cardId,
    required ImageApiProtocol protocol,
    required String baseUrl,
    required String primaryModel,
    required List<ModelCatalogEntry> models,
    required ImageQuality quality,
    String? newApiKey,
  }) => _writeRole(() async {
    await ensureInitialized();
    _requireCard(cardId);
    final image = imageModelFor(cardId);
    final EndpointValidationDto check = validateImageEndpoint(
      protocol: protocol,
      rawBaseUrl: baseUrl,
    );
    if (!check.isValid) {
      throw StateError(check.errorMessage);
    }

    const scope = LunaModelKeyScope.image;
    final slot = await _prepareModelKey(scope, newApiKey);
    if (_initialized) {
      image.value = await saveImageProviderConfig(
        keySlot: slot,
        cardId: cardId,
        protocol: protocol,
        baseUrl: check.normalizedBaseUrl,
        primaryModel: primaryModel,
        models: models,
        quality: quality,
      );
    } else {
      final current = image.value;
      final text = textModelFor(cardId).value;
      final hasDedicated = current.hasApiKey && !current.inheritsTextApiKey;
      final inherits =
          !hasDedicated &&
          text.hasApiKey &&
          _sameProviderOrigin(text.baseUrl, check.normalizedBaseUrl);
      image.value = ImageProviderConfigDto(
        protocol: protocol,
        baseUrl: check.normalizedBaseUrl,
        primaryModel: primaryModel.trim(),
        models: List<ModelCatalogEntry>.unmodifiable(models),
        quality: quality,
        hasApiKey: hasDedicated || inherits,
        apiKeyPreview: hasDedicated
            ? current.apiKeyPreview
            : (inherits ? text.apiKeyPreview : ''),
        inheritsTextApiKey: inherits,
      );
    }
    if (slot != null) {
      if (_modelApiReady) {
        modelKeyPool(scope).bindingChanged();
      } else {
        await _bindModelKey(scope, cardId, slot);
      }
    }
    return image.value;
  });

  static Future<FetchModelsResultDto> fetchImageModelsList({
    required String cardId,
    required ImageApiProtocol protocol,
    required String baseUrl,
    String? apiKeyOverride,
  }) async {
    await ensureInitialized();
    final image = imageModelFor(cardId);
    if (!_initialized) {
      return FetchModelsResultDto(
        ok: false,
        statusCode: 0,
        latencyMs: 0,
        fetchedCount: 0,
        models: image.value.models,
        primaryModel: image.value.primaryModel,
        message: 'Rust 核心尚未在当前环境加载',
      );
    }
    return await fetchImageModels(
      cardId: cardId,
      protocol: protocol,
      rawBaseUrl: baseUrl,
      apiKeyOverride: (apiKeyOverride ?? '').trim().isEmpty
          ? null
          : apiKeyOverride!.trim(),
    );
  }

  static Future<ConnectionTestResultDto> testImageConnection({
    required String cardId,
    required ImageApiProtocol protocol,
    required String baseUrl,
    required String modelId,
    String? apiKeyOverride,
  }) async {
    await ensureInitialized();
    if (!_initialized) {
      const ConnectionTestResultDto unavailable = ConnectionTestResultDto(
        ok: false,
        statusCode: 0,
        latencyMs: 0,
        probedEndpoint: '',
        message: 'Rust 核心未就绪',
        detail: '当前环境未加载本地 Rust 动态库',
      );
      return unavailable;
    }
    final ConnectionTestResultDto res = await testImageProviderConnection(
      cardId: cardId,
      protocol: protocol,
      rawBaseUrl: baseUrl,
      modelId: modelId,
      apiKeyOverride: (apiKeyOverride ?? '').trim().isEmpty
          ? null
          : apiKeyOverride!.trim(),
    );
    return res;
  }

  static Future<GeneratedImageResultDto?> generateImage({
    required String cardId,
    required String prompt,
    required bool isGif,
    ChatImageInput? referenceImage,
  }) async {
    await ensureInitialized();
    if (!_initialized || !isImageProviderReadyFor(cardId)) {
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
    await ensureInitialized();
    if (!_initialized || !isLiveProviderReadyFor(cardId)) {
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
      LunaDiagnostics.record(LunaEvent.memoryFailed);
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

  /// Persists global appearance configuration atomically in Rust and updates UI live.
  static Future<void> _appearanceWrites = Future<void>.value();
  static int _appearanceRevision = 0;

  static Future<AppearanceConfigDto> updateAppearance(
    AppearanceConfigDto nextConfig,
  ) {
    final revision = ++_appearanceRevision;
    appearanceConfig.value = nextConfig;
    final saved = _appearanceWrites.then((_) async {
      await ensureInitialized();
      if (!_initialized) return nextConfig;
      return saveAppearanceConfig(config: nextConfig);
    });
    _appearanceWrites = saved.then<void>(
      (_) {},
      onError: (Object _, StackTrace _) {},
    );
    return saved.then(
      (config) {
        if (revision == _appearanceRevision) appearanceConfig.value = config;
        return config;
      },
      onError: (Object error, StackTrace trace) {
        if (revision == _appearanceRevision && _initialized) {
          appearanceConfig.value = loadAppearanceConfig();
        }
        throw error;
      },
    );
  }

  static String get _today =>
      formatDeviceLocalTime(DateTime.now()).substring(0, 10);

  static Future<int> countMemoryEntries(String cardId) async {
    await ensureInitialized();
    _requireCard(cardId);
    if (_modelApiReady && hasMemoryStorage) {
      return countCharacterMemoryEntries(cardId: cardId);
    }
    return _fallbackMemoryVaults[cardId]?.entries.length ?? 0;
  }

  static Future<MemoryCheckpointDto?> conversationMemoryCheckpoint({
    required String conversationId,
    required String cardId,
  }) async {
    if (!hasMemoryStorage) return null;
    return readMemoryCheckpoint(conversationId: conversationId, cardId: cardId);
  }

  static Future<MemoryCheckpointDto?> syncMemoryHistory(
    MemoryHistorySyncDto history,
  ) => syncConversationMemoryHistory(history: history);

  static Future<MemoryCheckpointDto?> syncIndexedRetractions(String conversationId, String cardId, List<String> ids, int version) =>
      syncMemoryRetractions(conversationId: conversationId, cardId: cardId, messageIds: ids, historyVersion: version);

  static Future<void> reconcileStoredMemory(List<String> conversationIds) =>
      reconcileMemoryHistory(conversationIds: conversationIds);

  static Future<void> deleteMemoryHistory(
    String conversationId,
    String cardId,
  ) async {
    if (!hasMemoryStorage) return;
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
    if (result.committed && activeCharacterCard.id == cardId) {
      await _refreshActiveMemory();
    }
    return result;
  }

  static Future<void> reflectMemory(
    String cardId, {
    required bool idle,
    required int requestId,
  }) async {
    final changed = await reflectCharacterMemory(
      cardId: cardId,
      today: _today,
      idle: idle,
      allowRemote: isLiveProviderReadyFor(cardId),
      requestId: requestId,
    );
    if (changed && activeCharacterCard.id == cardId) {
      await _refreshActiveMemory();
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
        ),
      );

  static CharacterMemoryVaultDto _publishMemory(CharacterMemoryVaultDto vault) {
    final current = activeCharacterMemory.value;
    if (activeCharacterCard.id == vault.cardId &&
        (current.cardId != vault.cardId ||
            current.updatedAtMs <= vault.updatedAtMs)) {
      activeCharacterMemory.value = vault;
    }
    return vault;
  }

  static Future<CharacterMemoryVaultDto> loadMemoryVault({
    String? cardId,
  }) async {
    await ensureInitialized();
    final card = cardId == null ? activeCharacterCard : characterCard(cardId);
    if (card == null) throw StateError('该角色卡已删除');
    final vault = hasMemoryStorage
        ? await loadCharacterMemory(cardId: card.id, today: _today)
        : _fallbackMemoryFor(card.id, card.name);
    return _publishMemory(vault);
  }

  static CharacterMemoryVaultDto _saveFallbackMemory(
    String cardId, {
    String? summary,
    List<MemoryEntryDto>? entries,
    List<RecentMemoryBackgroundDto>? recentBackground,
  }) {
    final card = characterCard(cardId);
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
    await ensureInitialized();
    if (hasMemoryStorage) {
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
        ),
      ],
    );
  }

  static Future<CharacterMemoryVaultDto> toggleMemoryPin({
    required String cardId,
    required String entryId,
  }) async {
    await ensureInitialized();
    if (hasMemoryStorage) {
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
    await ensureInitialized();
    if (hasMemoryStorage) {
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
      id: entry.id,
      content: entry.content,
      editableContent: entry.editableContent,
      importance: entry.importance,
      pinned: pinned(entry),
      active: true,
      activation: activation,
      createdAtMs: entry.createdAtMs,
      updatedAtMs: DateTime.now().millisecondsSinceEpoch,
    );
    return _saveFallbackMemory(cardId, entries: entries);
  }

  static Future<CharacterMemoryVaultDto> removeRecentMemoryBackground({
    required String cardId,
    required RecentMemoryBackgroundDto background,
  }) async {
    await ensureInitialized();
    if (!hasMemoryStorage) throw StateError('这段语境已变更');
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
    await ensureInitialized();
    if (hasMemoryStorage) {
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
    await ensureInitialized();
    if (hasMemoryStorage) {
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
    await ensureInitialized();
    if (hasMemoryStorage) {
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
  }) async {
    await ensureInitialized();
    if (hasMemoryStorage) {
      final request = beginMemoryRequest(cardId);
      if (request == null) throw StateError('记忆存储尚未初始化');
      try {
        await syncHistoryBeforeMemoryRefresh?.call(cardId);
        return _publishMemory(
          await refreshCharacterMemorySummary(
            cardId: cardId,
            today: _today,
            requestId: request,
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

  static EndpointValidationDto _fallbackValidateEndpoint(
    ApiProtocol protocol,
    String rawBaseUrl, {
    ImageApiProtocol? image,
  }) {
    EndpointValidationDto invalid(String message) => EndpointValidationDto(
      isValid: false,
      normalizedBaseUrl: '',
      modelsEndpoint: '',
      chatEndpoint: '',
      isLoopback: false,
      errorMessage: message,
    );
    if (rawBaseUrl.isEmpty) return invalid('请输入 API 地址');
    if (utf8.encode(rawBaseUrl).length > 512) return invalid('API 地址过长');
    if (RegExp(r'[\s\x00-\x1f\x7f\\]').hasMatch(rawBaseUrl)) {
      return invalid('API 地址不能包含空白、控制字符或反斜杠');
    }
    final uri = Uri.tryParse(rawBaseUrl);
    if (uri == null ||
        !uri.hasAuthority ||
        uri.host.isEmpty ||
        uri.port > 65535 ||
        (uri.scheme != 'http' && uri.scheme != 'https')) {
      return invalid('API 地址需以 http:// 或 https:// 开头，并包含有效主机名');
    }
    if (uri.userInfo.isNotEmpty || uri.hasQuery || uri.hasFragment) {
      return invalid('API 基础地址不能包含凭据、查询参数或锚点');
    }
    final ip = InternetAddress.tryParse(uri.host);
    final isLoopback =
        uri.host.replaceFirst(RegExp(r'\.$'), '') == 'localhost' ||
        (ip?.isLoopback ?? false);
    var path = uri.path.replaceAll(_trailingSlashes, '');
    if (image != null) {
      path = path.replaceFirst(
        RegExp(r'/images/(generations|edits)$', caseSensitive: false),
        '',
      );
    }
    path = path.replaceFirst(
      RegExp(r'/(chat/completions|responses|messages|models)$'),
      '',
    );
    final clean = uri
        .replace(path: path)
        .toString()
        .replaceAll(_trailingSlashes, '');
    final prefix = path.isNotEmpty
        ? clean
        : '$clean/${protocol == ApiProtocol.gemini ? "v1beta" : "v1"}';
    final modelsUrl = '$prefix/models';
    final chatUrl = switch (image) {
      ImageApiProtocol.openAiImages => '$clean/images/generations',
      ImageApiProtocol.openAiChatImage => '$clean/chat/completions',
      ImageApiProtocol.geminiImage => '$clean/models/{model}:generateContent',
      null => switch (protocol) {
        ApiProtocol.openAiCompatible => '$prefix/chat/completions',
        ApiProtocol.anthropic => '$prefix/messages',
        ApiProtocol.gemini => '$prefix/models/{model}:generateContent',
      },
    };
    return EndpointValidationDto(
      isValid: true,
      normalizedBaseUrl: clean,
      modelsEndpoint: modelsUrl,
      chatEndpoint: chatUrl,
      isLoopback: isLoopback,
      errorMessage: '',
    );
  }
}

extension LunaCardDisplayName on CharacterCardDto {
  String get displayName {
    final remark = remarkName.trim();
    if (remark.isNotEmpty) return remark;
    final fallback = name.trim();
    return fallback.isEmpty ? 'Luna' : fallback;
  }
}
