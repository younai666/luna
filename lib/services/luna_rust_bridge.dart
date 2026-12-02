import 'dart:async';

import 'package:flutter/foundation.dart';

import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_model_keys.dart';
import 'package:luna/services/luna_secure_vault.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/image_generation.dart';
import 'package:luna/src/rust/api/luna_core.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_appearance.dart';

/// Bridges Flutter UI interactions with Luna's Rust core (`rust_lib_luna`)
/// over `flutter_rust_bridge` and coordinates Android Keystore
/// secret loading without ever persisting API keys in plaintext.
class LunaRustBridge {
  static final _trailingPunctuation = RegExp(r'[。！？.!?]+$');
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
    isDefault: true,
  );

  static const int defaultImmersiveCharDelayMs = 500;
  static const int _fallbackImpressionLimit = 560;

  static const ImmersiveModeConfigDto _defaultImmersive =
      ImmersiveModeConfigDto(
        enabled: true,
        boundCardId: 'luna_default',
        boundCardName: 'Luna',
        mergeSendEnabled: false,
        mergeSendDelayMs: 5000,
        charDelayMs: defaultImmersiveCharDelayMs,
        removePunctuation: false,
        customPrompt: '你正在和用户用即时消息日常聊天。完全沉浸在角色中，像真人发消息一样自然回复，长短和条数随当下对话决定。只写纯文本口语对话，不用星号或括号描写动作、神态或心理。',
      );

  static bool _initialized = false;
  static bool _memoryStorageReady = false;

  static bool get hasMemoryStorage => _initialized && _memoryStorageReady;
  static Future<void>? _initInFlight;
  static final Completer<void> _appearanceReady = Completer<void>();
  static String _status = 'uninitialized';

  // Reactive state shared across Home, Customize, Settings, Persona & Immersive screens.
  static final ValueNotifier<ProviderConfigDto> providerConfig =
      ValueNotifier<ProviderConfigDto>(
        const ProviderConfigDto(
          protocol: ApiProtocol.openAiCompatible,
          baseUrl: 'https://api.openai.com/v1',
          primaryModel: '',
          models: <ModelCatalogEntry>[],
          hasApiKey: false,
          apiKeyPreview: '',
          contextLength: 262144,
          contextThreshold: 209715,
          reasoningEffort: ReasoningEffort.off,
        ),
      );

  static final ValueNotifier<AppSettingsDto> appSettings =
      ValueNotifier<AppSettingsDto>(
        const AppSettingsDto(
          hapticsEnabled: true,
          softGlassRim: false,
          autoSaveDraft: true,
        ),
      );

  static final ValueNotifier<PersonaConfigDto> personaConfig =
      ValueNotifier<PersonaConfigDto>(
        const PersonaConfigDto(name: 'Luna', systemPrompt: ''),
      );

  static final ValueNotifier<PersonaLibraryDto> personaLibrary =
      ValueNotifier<PersonaLibraryDto>(
        const PersonaLibraryDto(
          activeCardId: 'luna_default',
          cards: <CharacterCardDto>[_defaultCharacterCard],
        ),
      );

  static final ValueNotifier<ImmersiveModeConfigDto> immersiveConfig =
      ValueNotifier<ImmersiveModeConfigDto>(_defaultImmersive);

  static final ValueNotifier<AppearanceConfigDto> appearanceConfig =
      ValueNotifier<AppearanceConfigDto>(lunaDefaultAppearance);

  static final ValueNotifier<ConnectionTestResultDto?> lastConnectionTest =
      ValueNotifier<ConnectionTestResultDto?>(null);

  static final ValueNotifier<ImageProviderConfigDto> imageProviderConfig =
      ValueNotifier<ImageProviderConfigDto>(
        const ImageProviderConfigDto(
          protocol: ImageApiProtocol.openAiImages,
          baseUrl: 'https://api.openai.com/v1',
          primaryModel: '',
          models: <ModelCatalogEntry>[],
          quality: ImageQuality.auto,
          hasApiKey: false,
          apiKeyPreview: '',
          inheritsTextApiKey: false,
        ),
      );

  static final ValueNotifier<ConnectionTestResultDto?> lastImageConnectionTest =
      ValueNotifier<ConnectionTestResultDto?>(null);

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

  static final _textModelKeys = LunaModelKeyStore(
    LunaModelKeyScope.text,
    onActiveKeyChanged: (key) => _applyModelKey(LunaModelKeyScope.text, key),
  );
  static final _imageModelKeys = LunaModelKeyStore(
    LunaModelKeyScope.image,
    onActiveKeyChanged: (key) => _applyModelKey(LunaModelKeyScope.image, key),
  );

  static LunaModelKeyStore _modelKeys(LunaModelKeyScope scope) =>
      scope == LunaModelKeyScope.image ? _imageModelKeys : _textModelKeys;

  static ValueListenable<LunaModelKeySelection?> modelKeySelection(
    LunaModelKeyScope scope,
  ) => _modelKeys(scope).selection;

  static Future<void> loadModelKeys(LunaModelKeyScope scope) async {
    await ensureInitialized();
    final store = _modelKeys(scope);
    if (store.selection.value != null) return;
    try {
      final key = await store.loadActiveKey();
      if (!_initialized) _applyModelKey(scope, key);
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.vaultFailed);
      rethrow;
    }
  }

  static Future<void> saveModelKey(LunaModelKeyScope scope, String key) async {
    await loadModelKeys(scope);
    await _modelKeys(scope).add(key);
  }

  static Future<void> selectModelKey(
    LunaModelKeyScope scope,
    int? index,
  ) async {
    await loadModelKeys(scope);
    await _modelKeys(scope).select(index);
  }

  static Future<void> removeModelKey(LunaModelKeyScope scope, int index) async {
    await loadModelKeys(scope);
    await _modelKeys(scope).remove(index);
  }

  static void _applyModelKey(LunaModelKeyScope scope, String? key) {
    final isText = scope == LunaModelKeyScope.text;
    final image = imageProviderConfig.value;
    final imageUsesText = !image.hasApiKey || image.inheritsTextApiKey;
    if (isText) lastConnectionTest.value = null;
    if (!isText || imageUsesText) lastImageConnectionTest.value = null;

    if (_initialized) {
      if (isText) {
        if (key == null) {
          clearRuntimeApiKey();
        } else {
          setRuntimeApiKey(apiKey: key);
        }
        providerConfig.value = loadProviderConfig();
      } else if (key == null) {
        clearRuntimeImageApiKey();
      } else {
        setRuntimeImageApiKey(apiKey: key);
      }
      if (!isText || imageUsesText) {
        imageProviderConfig.value = loadImageProviderConfig();
      }
      return;
    }

    final current = providerConfig.value;
    final preview = key == null ? '' : LunaModelKeyStore.mask(key);
    if (isText) {
      providerConfig.value = ProviderConfigDto(
        protocol: current.protocol,
        baseUrl: current.baseUrl,
        primaryModel: current.primaryModel,
        models: current.models,
        hasApiKey: key != null,
        apiKeyPreview: preview,
        contextLength: current.contextLength,
        contextThreshold: current.contextThreshold,
        reasoningEffort: current.reasoningEffort,
      );
    }
    if (!isText || imageUsesText) {
      final hasDedicated = !isText && key != null;
      final text = providerConfig.value;
      final inherits =
          !hasDedicated &&
          text.hasApiKey &&
          _sameProviderOrigin(text.baseUrl, image.baseUrl);
      imageProviderConfig.value = ImageProviderConfigDto(
        protocol: image.protocol,
        baseUrl: image.baseUrl,
        primaryModel: image.primaryModel,
        models: image.models,
        quality: image.quality,
        hasApiKey: hasDedicated || inherits,
        apiKeyPreview: hasDedicated
            ? preview
            : (inherits ? text.apiKeyPreview : ''),
        inheritsTextApiKey: inherits,
      );
    }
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
    if (card == null) return 'Luna';
    final String remark = card.remarkName.trim();
    if (remark.isNotEmpty) return remark;
    final String name = card.name.trim();
    return name.isEmpty ? 'Luna' : name;
  }

  static bool get isLiveProviderReady {
    final ProviderConfigDto cfg = providerConfig.value;
    if (cfg.primaryModel.trim().isEmpty) return false;
    final EndpointValidationDto check = validateEndpoint(
      protocol: cfg.protocol,
      rawBaseUrl: cfg.baseUrl,
    );
    if (!check.isValid) return false;
    return cfg.hasApiKey || check.isLoopback;
  }

  static bool get isImageProviderReady {
    final ImageProviderConfigDto cfg = imageProviderConfig.value;
    if (cfg.primaryModel.trim().isEmpty) return false;
    final EndpointValidationDto check = validateImageEndpoint(
      protocol: cfg.protocol,
      rawBaseUrl: cfg.baseUrl,
    );
    if (!check.isValid) return false;
    return cfg.hasApiKey || check.isLoopback;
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
      final secrets = (
        _readVaultSecret(_textModelKeys.loadActiveKey),
        _readVaultSecret(_imageModelKeys.loadActiveKey),
      ).wait;
      final storageDir = await LunaSecureVault.getStorageDir();
      if (storageDir != null) {
        await initStorage(dataDir: storageDir);
        _memoryStorageReady = true;
      }
      appearanceConfig.value = loadAppearanceConfig();
      appSettings.value = loadAppSettings();
      personaLibrary.value = loadPersonaLibrary();
      personaConfig.value = loadPersonaConfig();
      immersiveConfig.value = loadImmersiveConfig();
      _appearanceReady.complete();

      final (secret, imageSecret) = await secrets;
      if (secret != null) setRuntimeApiKey(apiKey: secret);
      if (imageSecret != null) setRuntimeImageApiKey(apiKey: imageSecret);
      providerConfig.value = loadProviderConfig();
      imageProviderConfig.value = loadImageProviderConfig();
      _status = engineStatus();
      _initialized = true;
      unawaited(_refreshActiveMemory());
      LunaDiagnostics.record(LunaEvent.engineReady);
    } catch (_) {
      _status = 'unavailable';
      LunaDiagnostics.record(LunaEvent.engineFailed);
    } finally {
      if (!_appearanceReady.isCompleted) _appearanceReady.complete();
      _initInFlight = null;
    }
  }

  static Future<String?> _readVaultSecret(
    Future<String?> Function() read,
  ) async {
    try {
      return await read();
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.vaultFailed);
      return null;
    }
  }

  static Future<void> _refreshActiveMemory() async {
    try {
      await loadMemoryVault();
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.memoryFailed);
    }
  }

  static int? beginRequest() => _initialized ? startLunaRequest() : null;

  static void cancelRequest(int? id) {
    if (id != null) cancelLunaRequest(id: id);
  }

  static CharacterCardDto? characterCard(String id) {
    for (final card in personaLibrary.value.cards) {
      if (card.id == id) return card;
    }
    return null;
  }

  static ImmersiveModeConfigDto immersiveFor(String cardId) {
    final current = immersiveConfig.value;
    if (current.boundCardId == cardId) return current;
    return (_initialized ? loadImmersiveConfigForCard(cardId: cardId) : null) ??
        _defaultImmersive;
  }

  static String protocolDefaultBaseUrl(ApiProtocol protocol) {
    if (_initialized) {
      try {
        return defaultBaseUrlForProtocol(protocol: protocol);
      } catch (_) {}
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
    if (_initialized) {
      try {
        return normalizeAndValidateEndpoint(
          protocol: protocol,
          rawBaseUrl: rawBaseUrl,
        );
      } catch (_) {}
    }
    return _fallbackValidateEndpoint(protocol, rawBaseUrl);
  }

  /// Persists non-sensitive provider configuration in Rust and (if provided)
  /// encrypts the new API key inside Android Keystore + zeroized Rust memory.
  static Future<ProviderConfigDto> saveCustomizeConfig({
    required ApiProtocol protocol,
    required String baseUrl,
    required String primaryModel,
    required List<ModelCatalogEntry> models,
    int? contextLength,
    int? contextThreshold,
    ReasoningEffort? reasoningEffort,
    String? newApiKey,
  }) async {
    await ensureInitialized();

    final ProviderConfigDto prev = providerConfig.value;
    final int effectiveCtxLen = (contextLength ?? prev.contextLength).clamp(
      4096,
      4194304,
    );
    final int effectiveThreshold = (contextThreshold ?? prev.contextThreshold)
        .clamp(1024, effectiveCtxLen);
    final ReasoningEffort effectiveEffort =
        reasoningEffort ?? prev.reasoningEffort;

    if (_initialized) {
      providerConfig.value = await saveProviderConfig(
        protocol: protocol,
        baseUrl: baseUrl,
        primaryModel: primaryModel,
        models: models,
        contextLength: effectiveCtxLen,
        contextThreshold: effectiveThreshold,
        reasoningEffort: effectiveEffort,
      );
    } else {
      final check = _fallbackValidateEndpoint(
        protocol,
        baseUrl.trim().isEmpty ? protocolDefaultBaseUrl(protocol) : baseUrl,
      );
      if (!check.isValid) throw StateError(check.errorMessage);
      providerConfig.value = ProviderConfigDto(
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
    if (_initialized) {
      imageProviderConfig.value = loadImageProviderConfig();
    } else if (_imageModelKeys.selection.value?.activeIndex == null) {
      _applyModelKey(LunaModelKeyScope.image, null);
    }
    final key = newApiKey?.trim();
    if (key != null && key.isNotEmpty) {
      await saveModelKey(LunaModelKeyScope.text, key);
    }
    return providerConfig.value;
  }

  /// Adds a manual model entry into the persisted catalog.
  static Future<ProviderConfigDto> addManualCatalogModel({
    required String modelId,
    bool setAsPrimary = false,
  }) async {
    await ensureInitialized();
    final String clean = modelId.trim();
    if (clean.isEmpty) {
      throw Exception('模型 ID 不能为空');
    }
    if (_initialized) {
      final ProviderConfigDto next = await addManualModel(
        modelId: clean,
        setAsPrimary: setAsPrimary,
      );
      providerConfig.value = next;
      return next;
    }
    final ProviderConfigDto prev = providerConfig.value;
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
    providerConfig.value = next;
    return next;
  }

  /// Removes a model entry from the catalog.
  static Future<ProviderConfigDto> deleteCatalogModel(String modelId) async {
    await ensureInitialized();
    if (_initialized) {
      final ProviderConfigDto next = await removeCatalogModel(modelId: modelId);
      providerConfig.value = next;
      return next;
    }
    final ProviderConfigDto prev = providerConfig.value;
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
    providerConfig.value = next;
    return next;
  }

  /// Fetches live models through Rust's TLS-hardened HTTP engine.
  static Future<FetchModelsResultDto> fetchModels({
    required ApiProtocol protocol,
    required String baseUrl,
    String? apiKeyOverride,
  }) async {
    await ensureInitialized();
    if (!_initialized) {
      return FetchModelsResultDto(
        ok: false,
        statusCode: 0,
        latencyMs: 0,
        fetchedCount: 0,
        models: providerConfig.value.models,
        primaryModel: providerConfig.value.primaryModel,
        message: 'Rust 核心尚未就绪，请在 Android 设备上运行以拉取实时模型列表',
      );
    }
    final FetchModelsResultDto result = await fetchRemoteModels(
      protocol: protocol,
      baseUrl: baseUrl,
      apiKeyOverride:
          (apiKeyOverride != null && apiKeyOverride.trim().isNotEmpty)
          ? apiKeyOverride.trim()
          : null,
    );
    if (result.ok) {
      providerConfig.value = loadProviderConfig();
    }
    return result;
  }

  /// Runs a live connectivity & auth probe through Rust core.
  static Future<ConnectionTestResultDto> testConnection({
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
      lastConnectionTest.value = unavailable;
      return unavailable;
    }
    final ConnectionTestResultDto result = await testProviderConnection(
      protocol: protocol,
      baseUrl: baseUrl,
      primaryModel: primaryModel,
      apiKeyOverride:
          (apiKeyOverride != null && apiKeyOverride.trim().isNotEmpty)
          ? apiKeyOverride.trim()
          : null,
    );
    lastConnectionTest.value = result;
    return result;
  }

  /// Persists non-sensitive app settings in Rust core.
  static Future<AppSettingsDto> updateAppSettings(
    AppSettingsDto nextSettings,
  ) async {
    await ensureInitialized();
    appSettings.value = nextSettings;
    if (_initialized) {
      try {
        final AppSettingsDto saved = await saveAppSettings(
          settings: nextSettings,
        );
        appSettings.value = saved;
        return saved;
      } catch (error) {
        if (kDebugMode) {
          debugPrint('[LunaRustBridge] saveAppSettings failed: $error');
        }
      }
    }
    return nextSettings;
  }

  /// Creates or updates a structured Operit-inspired roleplay character card.
  static Future<PersonaLibraryDto> saveCharacterCardEntry(
    CharacterCardDto card, {
    bool setActive = true,
  }) async {
    await ensureInitialized();
    if (_initialized) {
      final PersonaLibraryDto lib = await saveCharacterCard(
        card: card,
        setActive: setActive,
      );
      personaLibrary.value = lib;
      personaConfig.value = loadPersonaConfig();
      immersiveConfig.value = loadImmersiveConfig();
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
      isDefault: card.isDefault,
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
      nextCards.add(clean);
    }
    final String nextActiveId = setActive ? id : prev.activeCardId;
    final PersonaLibraryDto nextLib = PersonaLibraryDto(
      activeCardId: nextActiveId,
      cards: List<CharacterCardDto>.unmodifiable(nextCards),
    );
    personaLibrary.value = nextLib;
    final CharacterCardDto active = activeCharacterCard;
    personaConfig.value = PersonaConfigDto(
      name: active.name,
      systemPrompt: active.characterSetting,
    );
    final ImmersiveModeConfigDto imm = immersiveConfig.value;
    immersiveConfig.value = ImmersiveModeConfigDto(
      enabled: imm.enabled,
      boundCardId: active.id,
      boundCardName: active.name,
      mergeSendEnabled: imm.mergeSendEnabled,
      mergeSendDelayMs: imm.mergeSendDelayMs,
      charDelayMs: imm.charDelayMs,
      removePunctuation: imm.removePunctuation,
      customPrompt: imm.customPrompt,
    );
    activeCharacterMemory.value = _fallbackMemoryFor(active.id, active.name);
    return nextLib;
  }

  /// Switches active roleplay character card (and its bound Immersive Mode settings).
  static Future<PersonaLibraryDto> selectCharacterCard(String cardId) async {
    await ensureInitialized();
    if (_initialized) {
      final PersonaLibraryDto lib = await selectActiveCharacterCard(
        cardId: cardId,
      );
      personaLibrary.value = lib;
      personaConfig.value = loadPersonaConfig();
      immersiveConfig.value = loadImmersiveConfig();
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
    personaLibrary.value = nextLib;
    final CharacterCardDto active = activeCharacterCard;
    personaConfig.value = PersonaConfigDto(
      name: active.name,
      systemPrompt: active.characterSetting,
    );
    final ImmersiveModeConfigDto imm = immersiveConfig.value;
    immersiveConfig.value = ImmersiveModeConfigDto(
      enabled: imm.enabled,
      boundCardId: active.id,
      boundCardName: active.name,
      mergeSendEnabled: imm.mergeSendEnabled,
      mergeSendDelayMs: imm.mergeSendDelayMs,
      charDelayMs: imm.charDelayMs,
      removePunctuation: imm.removePunctuation,
      customPrompt: imm.customPrompt,
    );
    activeCharacterMemory.value = _fallbackMemoryFor(active.id, active.name);
    return nextLib;
  }

  /// Deletes a non-default character card.
  static Future<PersonaLibraryDto> deleteCharacterCardEntry(
    String cardId,
  ) async {
    await ensureInitialized();
    if (_initialized) {
      final PersonaLibraryDto lib = await deleteCharacterCard(cardId: cardId);
      personaLibrary.value = lib;
      personaConfig.value = loadPersonaConfig();
      immersiveConfig.value = loadImmersiveConfig();
      await _refreshActiveMemory();
      return lib;
    }
    final PersonaLibraryDto prev = personaLibrary.value;
    final List<CharacterCardDto> remaining = prev.cards
        .where((CharacterCardDto c) => c.id != cardId || c.isDefault)
        .toList(growable: false);
    final String nextActive = remaining.any((c) => c.id == prev.activeCardId)
        ? prev.activeCardId
        : remaining.first.id;
    _fallbackMemoryVaults.remove(cardId);
    final PersonaLibraryDto nextLib = PersonaLibraryDto(
      activeCardId: nextActive,
      cards: remaining,
    );
    personaLibrary.value = nextLib;
    final CharacterCardDto active = activeCharacterCard;
    personaConfig.value = PersonaConfigDto(
      name: active.name,
      systemPrompt: active.characterSetting,
    );
    activeCharacterMemory.value = _fallbackMemoryFor(active.id, active.name);
    return nextLib;
  }

  /// Saves Immersive Mode (Operit Waifu Mode) configuration bound to the active card.
  static Future<ImmersiveModeConfigDto> updateImmersiveConfig(
    ImmersiveModeConfigDto nextConfig,
  ) async {
    await ensureInitialized();
    immersiveConfig.value = nextConfig;
    if (_initialized) {
      final ImmersiveModeConfigDto saved = await saveImmersiveConfig(
        config: nextConfig,
      );
      immersiveConfig.value = saved;
      return saved;
    }
    return nextConfig;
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
    if (_initialized) {
      try {
        return normalizeAndValidateImageEndpoint(
          protocol: protocol,
          rawBaseUrl: rawBaseUrl,
        );
      } catch (_) {}
    }
    final ApiProtocol baseProto = protocol == ImageApiProtocol.geminiImage
        ? ApiProtocol.gemini
        : ApiProtocol.openAiCompatible;
    return validateEndpoint(protocol: baseProto, rawBaseUrl: rawBaseUrl);
  }

  static Future<ImageProviderConfigDto> saveImageConfiguration({
    required ImageApiProtocol protocol,
    required String baseUrl,
    required String primaryModel,
    required List<ModelCatalogEntry> models,
    required ImageQuality quality,
    String? newApiKey,
  }) async {
    await ensureInitialized();
    final EndpointValidationDto check = validateImageEndpoint(
      protocol: protocol,
      rawBaseUrl: baseUrl,
    );
    if (!check.isValid) {
      throw StateError(check.errorMessage);
    }

    if (_initialized) {
      imageProviderConfig.value = await saveImageProviderConfig(
        protocol: protocol,
        baseUrl: check.normalizedBaseUrl,
        primaryModel: primaryModel,
        models: models,
        quality: quality,
      );
    } else {
      final current = imageProviderConfig.value;
      final text = providerConfig.value;
      final hasDedicated = current.hasApiKey && !current.inheritsTextApiKey;
      final inherits =
          !hasDedicated &&
          text.hasApiKey &&
          _sameProviderOrigin(text.baseUrl, check.normalizedBaseUrl);
      imageProviderConfig.value = ImageProviderConfigDto(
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
    final key = newApiKey?.trim();
    if (key != null && key.isNotEmpty) {
      await saveModelKey(LunaModelKeyScope.image, key);
    }
    return imageProviderConfig.value;
  }

  static Future<FetchModelsResultDto> fetchImageModelsList({
    required ImageApiProtocol protocol,
    required String baseUrl,
    String? apiKeyOverride,
  }) async {
    await ensureInitialized();
    if (!_initialized) {
      return FetchModelsResultDto(
        ok: false,
        statusCode: 0,
        latencyMs: 0,
        fetchedCount: 0,
        models: imageProviderConfig.value.models,
        primaryModel: imageProviderConfig.value.primaryModel,
        message: 'Rust 核心尚未在当前环境加载',
      );
    }
    return await fetchImageModels(
      protocol: protocol,
      rawBaseUrl: baseUrl,
      apiKeyOverride: (apiKeyOverride ?? '').trim().isEmpty
          ? null
          : apiKeyOverride!.trim(),
    );
  }

  static Future<ConnectionTestResultDto> testImageConnection({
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
      lastImageConnectionTest.value = unavailable;
      return unavailable;
    }
    final ConnectionTestResultDto res = await testImageProviderConnection(
      protocol: protocol,
      rawBaseUrl: baseUrl,
      modelId: modelId,
      apiKeyOverride: (apiKeyOverride ?? '').trim().isEmpty
          ? null
          : apiKeyOverride!.trim(),
    );
    lastImageConnectionTest.value = res;
    return res;
  }

  static Future<GeneratedImageResultDto?> generateImage({
    required String prompt,
    required bool isGif,
    ChatImageInput? referenceImage,
  }) async {
    await ensureInitialized();
    if (!_initialized || !isImageProviderReady) {
      return null;
    }
    return generateLunaImage(
      prompt: prompt,
      isGif: isGif,
      referenceImage: referenceImage,
      apiKeyOverride: null,
    );
  }

  /// Sends a live chat completion through Rust with active CharacterCard,
  /// ReasoningEffort, optional silent compacted memory, and Immersive segmentation.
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
    if (!_initialized || !isLiveProviderReady) {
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

  /// Turns deliberately separated lines into Immersive Mode chat bubbles.
  static List<String> splitImmersiveReply(
    String text, {
    bool removePunctuation = false,
  }) {
    if (_initialized) {
      try {
        return splitImmersiveSegments(
          content: text,
          removePunctuation: removePunctuation,
        );
      } catch (_) {}
    }
    final List<String> parts = text
        .split('\n')
        .map((line) {
          final text = line.trim();
          if (!removePunctuation ||
              text.endsWith('...') ||
              text.endsWith('…')) {
            return text;
          }
          return text.replaceFirst(_trailingPunctuation, '').trimRight();
        })
        .where((String s) => s.isNotEmpty)
        .toList(growable: false);
    return parts.isEmpty ? <String>[text.trim()] : parts;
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
  }) async {
    final result = await observeConversationMemory(
      conversationId: conversationId,
      cardId: cardId,
      today: _today,
      requestId: requestId,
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
      allowRemote: isLiveProviderReady,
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
      return _publishMemory(
        await refreshCharacterMemorySummary(cardId: cardId, today: _today),
      );
    }
    final previous = await loadMemoryVault(cardId: cardId);
    if (previous.entries.isNotEmpty) throw StateError('请先配置文本模型');
    return previous;
  }

  static EndpointValidationDto _fallbackValidateEndpoint(
    ApiProtocol protocol,
    String rawBaseUrl,
  ) {
    final String trimmed = rawBaseUrl.trim();
    if (trimmed.isEmpty) {
      return const EndpointValidationDto(
        isValid: false,
        normalizedBaseUrl: '',
        modelsEndpoint: '',
        chatEndpoint: '',
        isLoopback: false,
        errorMessage: '请输入 API 地址（例如 https://api.openai.com/v1）',
      );
    }
    final Uri? uri = Uri.tryParse(trimmed);
    if (uri == null || !uri.hasScheme || uri.host.isEmpty) {
      return const EndpointValidationDto(
        isValid: false,
        normalizedBaseUrl: '',
        modelsEndpoint: '',
        chatEndpoint: '',
        isLoopback: false,
        errorMessage: 'API 地址格式不正确，请包含 https:// 前缀',
      );
    }
    final bool isLoopback =
        uri.host == 'localhost' || uri.host == '127.0.0.1' || uri.host == '::1';
    if (uri.scheme != 'https' && !(uri.scheme == 'http' && isLoopback)) {
      return const EndpointValidationDto(
        isValid: false,
        normalizedBaseUrl: '',
        modelsEndpoint: '',
        chatEndpoint: '',
        isLoopback: false,
        errorMessage: '出于密钥传输安全，公网 API 必须使用 HTTPS（仅本地回环允许 HTTP）',
      );
    }
    final String clean = trimmed.replaceAll(_trailingSlashes, '');
    const String modelsSuffix = '/models';
    final String modelsUrl = '$clean$modelsSuffix';
    final String chatUrl = switch (protocol) {
      ApiProtocol.openAiCompatible => '$clean/chat/completions',
      ApiProtocol.anthropic => '$clean/messages',
      ApiProtocol.gemini => '$clean/models/{model}:generateContent',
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
