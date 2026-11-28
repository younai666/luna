import 'package:flutter/foundation.dart';

import 'package:luna/services/luna_secure_vault.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/context_compaction.dart';
import 'package:luna/src/rust/api/image_generation.dart';
import 'package:luna/src/rust/api/luna_core.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/frb_generated.dart';

/// Bridges Flutter UI interactions with Luna's Rust core (`rust_lib_luna`)
/// over `flutter_rust_bridge` and coordinates hardware-backed Android Keystore
/// secret loading without ever persisting API keys in plaintext.
class LunaRustBridge {
  const LunaRustBridge._();

  // Matches Rust core's 256 KiB cap so huge pastes don't saturate FFI codecs.
  static const int _maxDraftCodeUnits = 256 * 1024;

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

  static const ImmersiveModeConfigDto _defaultImmersive =
      ImmersiveModeConfigDto(
        enabled: false,
        boundCardId: 'luna_default',
        boundCardName: 'Luna',
        mergeSendEnabled: false,
        mergeSendDelayMs: 5000,
        charDelayMs: 250,
        removePunctuation: false,
        customPrompt: '你正在与用户进行日常即时通讯聊天。请完全沉浸在角色中，像真人聊天一样分成自然简短的句子回复；禁止使用星号或括号描写动作、神态或心理活动，只使用纯文本口语对话。',
      );

  static bool _initialized = false;
  static Future<void>? _initInFlight;
  static String _status = 'uninitialized';
  static String? _pendingDraft;
  static String? _lastSyncedText;
  static DraftState? _lastDraftState;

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
      ValueNotifier<AppearanceConfigDto>(
        const AppearanceConfigDto(
          presetId: 'oled_sakura',
          accentColor: 0xFFF973A8,
          chatBgColor: 0xFF000000,
          chatBgImagePath: '',
          settingsBgColor: 0xFF000000,
          settingsBgImagePath: '',
          userBubbleColor: 0xFF470125,
          aiBubbleColor: 0xFF381D1A,
        ),
      );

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
          entries: <MemoryEntryDto>[],
          updatedAtMs: 0,
          totalTurnsIngested: 0,
        ),
      );

  static final Map<String, CharacterMemoryVaultDto> _fallbackMemoryVaults =
      <String, CharacterMemoryVaultDto>{};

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
  static String get activeDisplayName {
    final CharacterCardDto card = activeCharacterCard;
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
    return cfg.hasApiKey || providerConfig.value.hasApiKey || check.isLoopback;
  }

  static Future<void> ensureInitialized() {
    if (_initialized || _status == 'unavailable') return Future<void>.value();
    return _initInFlight ??= _performInit();
  }

  static Future<void> _performInit() async {
    try {
      await RustLib.init();
      final (storageDir, secret, imageSecret) = await (
        LunaSecureVault.getStorageDir(),
        LunaSecureVault.loadApiKey(),
        LunaSecureVault.loadImageApiKey(),
      ).wait;
      if (storageDir != null) initStorage(dataDir: storageDir);
      if (secret.isNotEmpty) setRuntimeApiKey(apiKey: secret);
      if (imageSecret.isNotEmpty) setRuntimeImageApiKey(apiKey: imageSecret);

      providerConfig.value = loadProviderConfig();
      appSettings.value = loadAppSettings();
      personaLibrary.value = loadPersonaLibrary();
      personaConfig.value = loadPersonaConfig();
      immersiveConfig.value = loadImmersiveConfig();
      appearanceConfig.value = loadAppearanceConfig();
      activeCharacterMemory.value = loadActiveCharacterMemory();
      imageProviderConfig.value = loadImageProviderConfig();
      _status = engineStatus();
      _initialized = true;

      final String? pending = _pendingDraft;
      _pendingDraft = null;
      if (pending != null) {
        syncDraft(pending);
      }
    } catch (_) {
      _status = 'unavailable';
    } finally {
      _initInFlight = null;
    }
  }

  /// Synchronizes the typing bar draft into Rust core and returns live metrics.
  static DraftState? syncDraft(String text) {
    final String bounded = _clampCodeUnitsSafely(text);
    if (!_initialized) {
      _pendingDraft = bounded;
      return null;
    }
    if (bounded == _lastSyncedText && _lastDraftState != null) {
      return _lastDraftState;
    }
    try {
      final DraftState state = updateDraft(text: bounded);
      _lastSyncedText = bounded;
      _lastDraftState = state;
      return state;
    } catch (error) {
      if (kDebugMode) {
        debugPrint('[LunaRustBridge] syncDraft failed: $error');
      }
      return null;
    }
  }

  /// Reads back the latest persisted draft stored in Rust memory.
  static String readDraft() {
    if (!_initialized) return _pendingDraft ?? '';
    try {
      return currentDraft();
    } catch (_) {
      return '';
    }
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

    final String trimmedNewKey = newApiKey?.trim() ?? '';
    if (trimmedNewKey.isNotEmpty) {
      await LunaSecureVault.saveApiKey(trimmedNewKey);
      if (_initialized) {
        setRuntimeApiKey(apiKey: trimmedNewKey);
      }
    }

    if (_initialized) {
      final ProviderConfigDto updated = saveProviderConfig(
        protocol: protocol,
        baseUrl: baseUrl,
        primaryModel: primaryModel,
        models: models,
        contextLength: effectiveCtxLen,
        contextThreshold: effectiveThreshold,
        reasoningEffort: effectiveEffort,
      );
      providerConfig.value = updated;
      return updated;
    }

    // Headless widget-test fallback when native Rust .so is absent.
    final EndpointValidationDto check = _fallbackValidateEndpoint(
      protocol,
      baseUrl.trim().isEmpty ? protocolDefaultBaseUrl(protocol) : baseUrl,
    );
    if (!check.isValid) {
      throw Exception(check.errorMessage);
    }
    final bool hasKey = trimmedNewKey.isNotEmpty || prev.hasApiKey;
    final String preview = trimmedNewKey.isNotEmpty
        ? _fallbackMaskSecret(trimmedNewKey)
        : prev.apiKeyPreview;
    final ProviderConfigDto next = ProviderConfigDto(
      protocol: protocol,
      baseUrl: check.normalizedBaseUrl,
      primaryModel: primaryModel.trim(),
      models: List<ModelCatalogEntry>.unmodifiable(models),
      hasApiKey: hasKey,
      apiKeyPreview: preview,
      contextLength: effectiveCtxLen,
      contextThreshold: effectiveThreshold,
      reasoningEffort: effectiveEffort,
    );
    providerConfig.value = next;
    return next;
  }

  /// Securely wipes the API key from both Android Keystore and Rust memory.
  static Future<ProviderConfigDto> clearSavedApiKey() async {
    await LunaSecureVault.deleteApiKey();
    if (_initialized) {
      clearRuntimeApiKey();
      final ProviderConfigDto next = loadProviderConfig();
      providerConfig.value = next;
      return next;
    }
    final ProviderConfigDto prev = providerConfig.value;
    final ProviderConfigDto next = ProviderConfigDto(
      protocol: prev.protocol,
      baseUrl: prev.baseUrl,
      primaryModel: prev.primaryModel,
      models: prev.models,
      hasApiKey: false,
      apiKeyPreview: '',
      contextLength: prev.contextLength,
      contextThreshold: prev.contextThreshold,
      reasoningEffort: prev.reasoningEffort,
    );
    providerConfig.value = next;
    return next;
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
      final ProviderConfigDto next = addManualModel(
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
      final ProviderConfigDto next = removeCatalogModel(modelId: modelId);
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
        final AppSettingsDto saved = saveAppSettings(settings: nextSettings);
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

  /// Persists legacy AI persona summary (also syncs active character card).
  static Future<PersonaConfigDto> updatePersona({
    required String name,
    required String systemPrompt,
  }) async {
    await ensureInitialized();
    final String cleanName = name.trim().isEmpty ? 'Luna' : name.trim();
    final String cleanPrompt = systemPrompt.trim();
    if (_initialized) {
      final PersonaConfigDto saved = savePersonaConfig(
        name: cleanName,
        systemPrompt: cleanPrompt,
      );
      personaLibrary.value = loadPersonaLibrary();
      personaConfig.value = loadPersonaConfig();
      immersiveConfig.value = loadImmersiveConfig();
      return saved;
    }
    final CharacterCardDto cur = activeCharacterCard;
    final CharacterCardDto nextCard = CharacterCardDto(
      id: cur.id,
      name: cleanName,
      remarkName: cur.remarkName,
      description: cur.description,
      characterSetting: cleanPrompt,
      openingStatement: cur.openingStatement,
      chatStyle: cur.chatStyle,
      advancedPrompt: cur.advancedPrompt,
      marks: cur.marks,
      isDefault: cur.isDefault,
    );
    await saveCharacterCardEntry(nextCard, setActive: true);
    return personaConfig.value;
  }

  /// Creates or updates a structured Operit-inspired roleplay character card.
  static Future<PersonaLibraryDto> saveCharacterCardEntry(
    CharacterCardDto card, {
    bool setActive = true,
  }) async {
    await ensureInitialized();
    if (_initialized) {
      final PersonaLibraryDto lib = saveCharacterCard(
        card: card,
        setActive: setActive,
      );
      personaLibrary.value = lib;
      personaConfig.value = loadPersonaConfig();
      immersiveConfig.value = loadImmersiveConfig();
      activeCharacterMemory.value = loadActiveCharacterMemory();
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
      final PersonaLibraryDto lib = selectActiveCharacterCard(cardId: cardId);
      personaLibrary.value = lib;
      personaConfig.value = loadPersonaConfig();
      immersiveConfig.value = loadImmersiveConfig();
      activeCharacterMemory.value = loadActiveCharacterMemory();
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
      final PersonaLibraryDto lib = deleteCharacterCard(cardId: cardId);
      personaLibrary.value = lib;
      personaConfig.value = loadPersonaConfig();
      immersiveConfig.value = loadImmersiveConfig();
      activeCharacterMemory.value = loadActiveCharacterMemory();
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
      final ImmersiveModeConfigDto saved = saveImmersiveConfig(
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

    final String trimmedKey = (newApiKey ?? '').trim();
    if (trimmedKey.isNotEmpty) {
      await LunaSecureVault.saveImageApiKey(trimmedKey);
      if (_initialized) {
        setRuntimeImageApiKey(apiKey: trimmedKey);
      }
    }

    if (_initialized) {
      final ImageProviderConfigDto saved = saveImageProviderConfig(
        protocol: protocol,
        baseUrl: check.normalizedBaseUrl,
        primaryModel: primaryModel,
        models: models,
        quality: quality,
      );
      imageProviderConfig.value = saved;
      return saved;
    }

    final bool hasDedicated =
        trimmedKey.isNotEmpty ||
        (imageProviderConfig.value.hasApiKey &&
            !imageProviderConfig.value.inheritsTextApiKey);
    final bool inherits = !hasDedicated && providerConfig.value.hasApiKey;
    final String preview = trimmedKey.isNotEmpty
        ? _maskKeyLocal(trimmedKey)
        : (hasDedicated
              ? imageProviderConfig.value.apiKeyPreview
              : (inherits ? providerConfig.value.apiKeyPreview : ''));
    final ImageProviderConfigDto local = ImageProviderConfigDto(
      protocol: protocol,
      baseUrl: check.normalizedBaseUrl,
      primaryModel: primaryModel.trim(),
      models: List<ModelCatalogEntry>.from(models),
      quality: quality,
      hasApiKey: hasDedicated || inherits,
      apiKeyPreview: preview,
      inheritsTextApiKey: inherits,
    );
    imageProviderConfig.value = local;
    return local;
  }

  static Future<void> deleteSavedImageApiKey() async {
    await LunaSecureVault.deleteImageApiKey();
    if (_initialized) {
      clearRuntimeImageApiKey();
      imageProviderConfig.value = loadImageProviderConfig();
    } else {
      final bool inherits = providerConfig.value.hasApiKey;
      final ImageProviderConfigDto cur = imageProviderConfig.value;
      imageProviderConfig.value = ImageProviderConfigDto(
        protocol: cur.protocol,
        baseUrl: cur.baseUrl,
        primaryModel: cur.primaryModel,
        models: cur.models,
        quality: cur.quality,
        hasApiKey: inherits,
        apiKeyPreview: inherits ? providerConfig.value.apiKeyPreview : '',
        inheritsTextApiKey: inherits,
      );
    }
  }

  static String _maskKeyLocal(String raw) {
    final String t = raw.trim();
    if (t.isEmpty) return '';
    if (t.length <= 8) return '${t.substring(0, 2)}••••';
    return '${t.substring(0, 4)}••••••${t.substring(t.length - 4)}';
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
    return await generateLunaImage(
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
    required String compactedMemory,
  }) async {
    await ensureInitialized();
    if (!_initialized || !isLiveProviderReady) {
      return null;
    }
    return await sendChatCompletion(
      messages: messages,
      compactedMemory: compactedMemory,
      systemPromptOverride: null,
      apiKeyOverride: null,
    );
  }

  /// Generates a fresh, persona-aware short live status text for the top
  /// Liquid Glass pill via the configured Text LLM (thinking disabled).
  static Future<String?> fetchLiveStatusHint({
    required String userMessage,
    required bool isPhotoIntent,
    required bool isGifIntent,
  }) async {
    await ensureInitialized();
    if (!_initialized || !isLiveProviderReady) {
      return null;
    }
    try {
      final String raw = await generateLiveStatusHint(
        userMessage: userMessage,
        isPhotoIntent: isPhotoIntent,
        isGifIntent: isGifIntent,
      );
      final String clean = raw.trim();
      return clean.isEmpty ? null : clean;
    } catch (_) {
      return null;
    }
  }

  /// Splits text into natural Immersive Mode short chat segments.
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
        .split(RegExp(r'(?<=[。！？~～!?])'))
        .map((String s) => s.trim())
        .where((String s) => s.isNotEmpty)
        .toList(growable: false);
    return parts.isEmpty ? <String>[text.trim()] : parts;
  }

  /// Persists global appearance configuration atomically in Rust and updates UI live.
  static Future<AppearanceConfigDto> updateAppearance(
    AppearanceConfigDto nextConfig,
  ) async {
    await ensureInitialized();
    appearanceConfig.value = nextConfig;
    if (_initialized) {
      try {
        final AppearanceConfigDto saved = saveAppearanceConfig(
          config: nextConfig,
        );
        appearanceConfig.value = saved;
        return saved;
      } catch (error) {
        if (kDebugMode) {
          debugPrint('[LunaRustBridge] saveAppearanceConfig failed: $error');
        }
      }
    }
    return nextConfig;
  }

  /// Evaluates active context tokens against `contextThreshold` and runs
  /// silent background anchored-iterative compaction when threshold is reached.
  static Future<CompactionResultDto?> runSilentContextCompaction({
    required String existingSummary,
    required List<ContextMessageDto> messages,
    bool useRemoteLlm = true,
  }) async {
    if (!_initialized) return null;
    try {
      final String activeSystem = buildActiveSystemPrompt();
      final CompactionResultDto res = await compactContextSilently(
        systemPrompt: activeSystem,
        existingSummary: existingSummary,
        messages: messages,
        useRemoteLlm: useRemoteLlm,
      );
      if (res.didCompact) {
        activeCharacterMemory.value = loadActiveCharacterMemory();
      }
      return res;
    } catch (error) {
      if (kDebugMode) {
        debugPrint('[LunaRustBridge] silent compaction skipped: $error');
      }
      return null;
    }
  }

  static String memoryCategoryLabel(MemoryCategory category) {
    switch (category) {
      case MemoryCategory.profile:
        return '画像';
      case MemoryCategory.fact:
        return '事实';
      case MemoryCategory.relationship:
        return '关系';
      case MemoryCategory.promise:
        return '约定';
      case MemoryCategory.episode:
        return '经历';
    }
  }

  static CharacterMemoryVaultDto _fallbackMemoryFor(
    String cardId,
    String cardName,
  ) {
    return _fallbackMemoryVaults.putIfAbsent(
      cardId,
      () => CharacterMemoryVaultDto(
        cardId: cardId,
        cardName: cardName,
        summary: '',
        entries: const <MemoryEntryDto>[],
        updatedAtMs: DateTime.now().millisecondsSinceEpoch,
        totalTurnsIngested: 0,
      ),
    );
  }

  static String _fallbackBuildSummary(List<MemoryEntryDto> entries) {
    if (entries.isEmpty) return '';
    return entries
        .take(6)
        .map((MemoryEntryDto e) => '· ${e.content}')
        .join('\n');
  }

  /// Loads the isolated memory vault for a given character card (or active card).
  static Future<CharacterMemoryVaultDto> loadMemoryVault({
    String? cardId,
  }) async {
    await ensureInitialized();
    final CharacterCardDto active = activeCharacterCard;
    final String targetId = (cardId == null || cardId.trim().isEmpty)
        ? active.id
        : cardId.trim();
    if (_initialized) {
      final CharacterMemoryVaultDto vault = loadCharacterMemory(
        cardId: targetId,
      );
      if (targetId == active.id) {
        activeCharacterMemory.value = vault;
      }
      return vault;
    }
    final CharacterMemoryVaultDto vault = _fallbackMemoryFor(
      targetId,
      active.name,
    );
    if (targetId == active.id) {
      activeCharacterMemory.value = vault;
    }
    return vault;
  }

  /// Adds or updates a single memory entry inside the specified character card's vault.
  static Future<CharacterMemoryVaultDto> saveMemoryEntry({
    required String cardId,
    String entryId = '',
    required MemoryCategory category,
    required String content,
    int importance = 3,
    bool pinned = false,
  }) async {
    await ensureInitialized();
    if (_initialized) {
      final CharacterMemoryVaultDto vault = addOrUpdateMemoryEntry(
        cardId: cardId,
        entryId: entryId,
        category: category,
        content: content,
        importance: importance,
        pinned: pinned,
      );
      if (cardId == activeCharacterCard.id) {
        activeCharacterMemory.value = vault;
      }
      return vault;
    }
    final String clean = content.trim();
    if (clean.isEmpty) {
      throw Exception('记忆内容不能为空');
    }
    final CharacterMemoryVaultDto prev = _fallbackMemoryFor(
      cardId,
      activeCharacterCard.name,
    );
    final int now = DateTime.now().millisecondsSinceEpoch;
    final List<MemoryEntryDto> nextEntries = List<MemoryEntryDto>.of(
      prev.entries,
    );
    if (entryId.trim().isNotEmpty) {
      final int idx = nextEntries.indexWhere((e) => e.id == entryId.trim());
      if (idx >= 0) {
        final MemoryEntryDto old = nextEntries[idx];
        nextEntries[idx] = MemoryEntryDto(
          id: old.id,
          category: category,
          content: clean,
          keywords: old.keywords,
          importance: importance.clamp(1, 5),
          pinned: pinned,
          createdAtMs: old.createdAtMs,
          updatedAtMs: now,
          hitCount: old.hitCount,
        );
      }
    } else {
      nextEntries.insert(
        0,
        MemoryEntryDto(
          id: 'mem_${now}_${nextEntries.length + 1}',
          category: category,
          content: clean,
          keywords: const <String>[],
          importance: importance.clamp(1, 5),
          pinned: pinned,
          createdAtMs: now,
          updatedAtMs: now,
          hitCount: 0,
        ),
      );
    }
    final CharacterMemoryVaultDto next = CharacterMemoryVaultDto(
      cardId: prev.cardId,
      cardName: prev.cardName,
      summary: _fallbackBuildSummary(nextEntries),
      entries: List<MemoryEntryDto>.unmodifiable(nextEntries),
      updatedAtMs: now,
      totalTurnsIngested: prev.totalTurnsIngested,
    );
    _fallbackMemoryVaults[cardId] = next;
    if (cardId == activeCharacterCard.id) {
      activeCharacterMemory.value = next;
    }
    return next;
  }

  /// Toggles whether a memory entry is pinned as permanent core memory.
  static Future<CharacterMemoryVaultDto> toggleMemoryPin({
    required String cardId,
    required String entryId,
  }) async {
    await ensureInitialized();
    if (_initialized) {
      final CharacterMemoryVaultDto vault = toggleMemoryEntryPin(
        cardId: cardId,
        entryId: entryId,
      );
      if (cardId == activeCharacterCard.id) {
        activeCharacterMemory.value = vault;
      }
      return vault;
    }
    final CharacterMemoryVaultDto prev = _fallbackMemoryFor(
      cardId,
      activeCharacterCard.name,
    );
    final List<MemoryEntryDto> nextEntries = prev.entries
        .map(
          (MemoryEntryDto e) => e.id == entryId
              ? MemoryEntryDto(
                  id: e.id,
                  category: e.category,
                  content: e.content,
                  keywords: e.keywords,
                  importance: e.importance,
                  pinned: !e.pinned,
                  createdAtMs: e.createdAtMs,
                  updatedAtMs: DateTime.now().millisecondsSinceEpoch,
                  hitCount: e.hitCount,
                )
              : e,
        )
        .toList(growable: false);
    final CharacterMemoryVaultDto next = CharacterMemoryVaultDto(
      cardId: prev.cardId,
      cardName: prev.cardName,
      summary: prev.summary,
      entries: nextEntries,
      updatedAtMs: DateTime.now().millisecondsSinceEpoch,
      totalTurnsIngested: prev.totalTurnsIngested,
    );
    _fallbackMemoryVaults[cardId] = next;
    if (cardId == activeCharacterCard.id) {
      activeCharacterMemory.value = next;
    }
    return next;
  }

  /// Removes a single memory entry from the character card's vault.
  static Future<CharacterMemoryVaultDto> removeMemoryEntry({
    required String cardId,
    required String entryId,
  }) async {
    await ensureInitialized();
    if (_initialized) {
      final CharacterMemoryVaultDto vault = deleteMemoryEntry(
        cardId: cardId,
        entryId: entryId,
      );
      if (cardId == activeCharacterCard.id) {
        activeCharacterMemory.value = vault;
      }
      return vault;
    }
    final CharacterMemoryVaultDto prev = _fallbackMemoryFor(
      cardId,
      activeCharacterCard.name,
    );
    final List<MemoryEntryDto> nextEntries = prev.entries
        .where((MemoryEntryDto e) => e.id != entryId)
        .toList(growable: false);
    final CharacterMemoryVaultDto next = CharacterMemoryVaultDto(
      cardId: prev.cardId,
      cardName: prev.cardName,
      summary: _fallbackBuildSummary(nextEntries),
      entries: nextEntries,
      updatedAtMs: DateTime.now().millisecondsSinceEpoch,
      totalTurnsIngested: prev.totalTurnsIngested,
    );
    _fallbackMemoryVaults[cardId] = next;
    if (cardId == activeCharacterCard.id) {
      activeCharacterMemory.value = next;
    }
    return next;
  }

  /// Directly updates the editable living summary text for a character card.
  static Future<CharacterMemoryVaultDto> saveMemorySummary({
    required String cardId,
    required String summary,
  }) async {
    await ensureInitialized();
    if (_initialized) {
      final CharacterMemoryVaultDto vault = updateCharacterMemorySummary(
        cardId: cardId,
        summary: summary,
      );
      if (cardId == activeCharacterCard.id) {
        activeCharacterMemory.value = vault;
      }
      return vault;
    }
    final CharacterMemoryVaultDto prev = _fallbackMemoryFor(
      cardId,
      activeCharacterCard.name,
    );
    final CharacterMemoryVaultDto next = CharacterMemoryVaultDto(
      cardId: prev.cardId,
      cardName: prev.cardName,
      summary: summary.trim(),
      entries: prev.entries,
      updatedAtMs: DateTime.now().millisecondsSinceEpoch,
      totalTurnsIngested: prev.totalTurnsIngested,
    );
    _fallbackMemoryVaults[cardId] = next;
    if (cardId == activeCharacterCard.id) {
      activeCharacterMemory.value = next;
    }
    return next;
  }

  /// Clears all stored memories and living summary for a single character card.
  static Future<CharacterMemoryVaultDto> wipeCharacterMemory({
    required String cardId,
  }) async {
    await ensureInitialized();
    if (_initialized) {
      final CharacterMemoryVaultDto vault = clearCharacterMemory(
        cardId: cardId,
      );
      if (cardId == activeCharacterCard.id) {
        activeCharacterMemory.value = vault;
      }
      return vault;
    }
    final CharacterMemoryVaultDto empty = CharacterMemoryVaultDto(
      cardId: cardId,
      cardName: activeCharacterCard.name,
      summary: '',
      entries: const <MemoryEntryDto>[],
      updatedAtMs: DateTime.now().millisecondsSinceEpoch,
      totalTurnsIngested: 0,
    );
    _fallbackMemoryVaults[cardId] = empty;
    if (cardId == activeCharacterCard.id) {
      activeCharacterMemory.value = empty;
    }
    return empty;
  }

  /// Silently extracts & merges new long-term memories from recent dialogue turns
  /// into the specified character card's isolated memory vault.
  static Future<MemoryIngestionResultDto?> ingestDialogueMemory({
    required String cardId,
    required List<ContextMessageDto> turns,
    bool useRemoteLlm = true,
  }) async {
    if (turns.isEmpty) return null;
    await ensureInitialized();
    if (!_initialized) return null;
    try {
      final MemoryIngestionResultDto result =
          await ingestDialogueToCharacterMemory(
            cardId: cardId,
            turns: turns,
            useRemoteLlm: useRemoteLlm,
          );
      if (cardId == activeCharacterCard.id) {
        activeCharacterMemory.value = result.vault;
      }
      return result;
    } catch (error) {
      if (kDebugMode) {
        debugPrint('[LunaRustBridge] memory ingestion skipped: $error');
      }
      return null;
    }
  }

  /// Regenerates a crisp, well-structured living summary ("记忆摘要") for a character card.
  static Future<CharacterMemoryVaultDto> regenerateMemorySummary({
    required String cardId,
    bool useRemoteLlm = true,
  }) async {
    await ensureInitialized();
    if (_initialized) {
      final CharacterMemoryVaultDto vault = await refreshCharacterMemorySummary(
        cardId: cardId,
        useRemoteLlm: useRemoteLlm,
      );
      if (cardId == activeCharacterCard.id) {
        activeCharacterMemory.value = vault;
      }
      return vault;
    }
    return loadMemoryVault(cardId: cardId);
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
    final String clean = trimmed.replaceAll(RegExp(r'/+$'), '');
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

  static String _fallbackMaskSecret(String raw) {
    if (raw.length <= 8) return '••••••••';
    return '${raw.substring(0, 4)}••••••${raw.substring(raw.length - 4)}';
  }

  static String _clampCodeUnitsSafely(String text) {
    if (text.length <= _maxDraftCodeUnits) return text;
    int end = _maxDraftCodeUnits;
    // Avoid splitting a UTF-16 surrogate pair at the truncation boundary.
    final int lastUnit = text.codeUnitAt(end - 1);
    if (lastUnit >= 0xD800 && lastUnit <= 0xDBFF) {
      end -= 1;
    }
    return text.substring(0, end);
  }
}
