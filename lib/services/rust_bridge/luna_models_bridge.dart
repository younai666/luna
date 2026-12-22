part of '../luna_rust_bridge.dart';

abstract final class _LunaModelBridge {
  static final _trailingSlashes = RegExp(r'/+$');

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
          LunaRustBridge._modelApiReady
              ? loadProviderConfig(cardId: cardId)
              : _emptyText,
        ),
      );
  static ValueNotifier<ProviderConfigDto> get providerConfig =>
      textModelFor(_LunaProfileBridge.activeCharacterCard.id);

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
          LunaRustBridge._modelApiReady
              ? loadImageProviderConfig(cardId: cardId)
              : _emptyImage,
        ),
      );

  static final _connectionTests =
      <String, ValueNotifier<ConnectionTestResultDto?>>{};
  static ValueNotifier<ConnectionTestResultDto?> connectionTestFor(
    String cardId,
  ) => _connectionTests.putIfAbsent(cardId, () => ValueNotifier(null));

  static final _textModelKeys = _createKeyStore(LunaModelKeyScope.text);
  static final _imageModelKeys = _createKeyStore(LunaModelKeyScope.image);
  static final _fallbackSlots = <(String, LunaModelKeyScope), String?>{};

  static LunaModelKeyStore _createKeyStore(LunaModelKeyScope scope) =>
      LunaModelKeyStore(
        scope,
        onPoolChanged: (ids, keys, legacy) {
          if (LunaRustBridge._modelApiReady) {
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

  static String? _keySlot(LunaModelKeyScope scope, String cardId) {
    if (LunaRustBridge._modelApiReady) {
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
    await LunaRustBridge.ensureInitialized();
    final store = modelKeyPool(scope);
    if (store.isLoaded) return;
    try {
      await store.load();
      for (final card in _LunaProfileBridge.personaLibrary.value.cards) {
        _refreshModels(card.id);
      }
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.vaultFailed);
      rethrow;
    }
  }

  static Future<String> saveModelKey(
    LunaModelKeyScope scope,
    String cardId,
    String key,
  ) => _LunaProfileBridge._writeRole(() async {
    await loadModelKeys(scope);
    _LunaProfileBridge._requireCard(cardId);
    final slot = await modelKeyPool(scope).add(key);
    await _bindModelKey(scope, cardId, slot);
    return slot;
  });

  static Future<String?> resolveModelKeyOverride(
    LunaModelKeyScope scope,
    String cardId,
    String slotId,
  ) async {
    await loadModelKeys(scope);
    if (_LunaProfileBridge.characterCard(cardId) == null) return null;
    if (_keySlot(scope, cardId) != slotId) return null;
    try {
      return await modelKeyPool(scope).readSecret(slotId);
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.vaultFailed);
      rethrow;
    }
  }

  static Future<void> selectModelKey(
    LunaModelKeyScope scope,
    String cardId,
    String? slot,
  ) => _LunaProfileBridge._writeRole(() async {
    await loadModelKeys(scope);
    _LunaProfileBridge._requireCard(cardId);
    await _bindModelKey(scope, cardId, slot);
  });

  static Future<void> removeModelKey(
    LunaModelKeyScope scope,
    String cardId,
    String slot,
  ) => _LunaProfileBridge._writeRole(() async {
    await loadModelKeys(scope);
    _LunaProfileBridge._requireCard(cardId);
    final store = modelKeyPool(scope);
    if (_LunaProfileBridge.personaLibrary.value.cards.any(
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
    if (LunaRustBridge._modelApiReady) {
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

  static void _refreshModels(String cardId) {
    if (!LunaRustBridge._modelApiReady ||
        _LunaProfileBridge.characterCard(cardId) == null) {
      return;
    }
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

  static bool isLiveProviderReadyFor(String cardId) {
    if (_LunaProfileBridge.characterCard(cardId) == null) return false;
    final cfg = textModelFor(cardId).value;
    if (cfg.primaryModel.trim().isEmpty) return false;
    final EndpointValidationDto check = validateEndpoint(
      protocol: cfg.protocol,
      rawBaseUrl: cfg.baseUrl,
    );
    return check.isValid;
  }

  static bool isImageProviderReadyFor(String cardId) {
    if (_LunaProfileBridge.characterCard(cardId) == null) return false;
    final cfg = imageModelFor(cardId).value;
    if (cfg.primaryModel.trim().isEmpty) return false;
    final EndpointValidationDto check = validateImageEndpoint(
      protocol: cfg.protocol,
      rawBaseUrl: cfg.baseUrl,
    );
    return check.isValid;
  }

  static String protocolDefaultBaseUrl(ApiProtocol protocol) {
    if (LunaRustBridge._modelApiReady) {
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
    return LunaRustBridge._modelApiReady
        ? normalizeAndValidateEndpoint(
            protocol: protocol,
            rawBaseUrl: rawBaseUrl,
          )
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
  }) => _LunaProfileBridge._writeRole(() async {
    await LunaRustBridge.ensureInitialized();
    _LunaProfileBridge._requireCard(cardId);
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
    if (LunaRustBridge._initialized) {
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
    if (LunaRustBridge._modelApiReady) {
      _refreshModels(cardId);
    } else {
      _applyFallbackKey(cardId, LunaModelKeyScope.image);
    }
    if (slot != null) {
      if (LunaRustBridge._modelApiReady) {
        connectionTestFor(cardId).value = null;
        modelKeyPool(scope).bindingChanged();
      } else {
        await _bindModelKey(scope, cardId, slot);
      }
    }
    if (LunaRustBridge.hasMemoryStorage &&
        (provider.value.primaryModel != prev.primaryModel ||
            provider.value.baseUrl != prev.baseUrl ||
            provider.value.protocol != prev.protocol ||
            slot != null)) {
      runLunaDetached(scheduleAiStickerTagging(), LunaEvent.storageFailed);
    }
    return provider.value;
  });

  /// Adds a manual model entry into the persisted catalog.
  static Future<ProviderConfigDto> addManualCatalogModel({
    required String cardId,
    required String modelId,
    bool setAsPrimary = false,
  }) async {
    await LunaRustBridge.ensureInitialized();
    final provider = textModelFor(cardId);
    final String clean = modelId.trim();
    if (clean.isEmpty) {
      throw Exception('模型 ID 不能为空');
    }
    if (LunaRustBridge._initialized) {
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
    await LunaRustBridge.ensureInitialized();
    final provider = textModelFor(cardId);
    if (LunaRustBridge._initialized) {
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
    await LunaRustBridge.ensureInitialized();
    final provider = textModelFor(cardId);
    if (!LunaRustBridge._initialized) {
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
    await LunaRustBridge.ensureInitialized();
    if (!LunaRustBridge._initialized) {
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

  static void _forgetCardModels(String cardId) {
    _textModels.remove(cardId);
    _imageModels.remove(cardId);
    _connectionTests.remove(cardId);
    _LunaChatBridge._fallbackProactive.remove(cardId);
    _fallbackSlots.removeWhere((key, _) => key.$1 == cardId);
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
    if (LunaRustBridge._modelApiReady) {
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
  }) => _LunaProfileBridge._writeRole(() async {
    await LunaRustBridge.ensureInitialized();
    _LunaProfileBridge._requireCard(cardId);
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
    if (LunaRustBridge._initialized) {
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
      if (LunaRustBridge._modelApiReady) {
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
    await LunaRustBridge.ensureInitialized();
    final image = imageModelFor(cardId);
    if (!LunaRustBridge._initialized) {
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
    await LunaRustBridge.ensureInitialized();
    if (!LunaRustBridge._initialized) {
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
