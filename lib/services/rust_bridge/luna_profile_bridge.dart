part of '../luna_rust_bridge.dart';

extension LunaCardDisplayName on CharacterCardDto {
  String get displayName {
    final remark = remarkName.trim();
    if (remark.isNotEmpty) return remark;
    final fallback = name.trim();
    return fallback.isEmpty ? 'Luna' : fallback;
  }
}

abstract final class _LunaProfileBridge {
  static const CharacterCardDto _defaultCharacterCard = CharacterCardDto(
    id: 'luna_default',
    name: 'Luna',
    remarkName: '',
    description: '温柔自然、细腻懂你的深夜陪伴者',
    characterSetting: '',
    relationshipBaseline: '',
    openingStatement: '',
    chatStyle: '',
    advancedPrompt: '',
    marks: '',
    avatarPath: '',
    isDefault: true,
    scene: '',
  );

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

  static final ValueNotifier<Map<String, RoleChatBackgroundDto>>
  roleChatBackgrounds = ValueNotifier<Map<String, RoleChatBackgroundDto>>(
    const <String, RoleChatBackgroundDto>{},
  );

  static Map<String, RoleChatBackgroundDto> _roleBackgroundMap(
    List<RoleChatBackgroundEntryDto> entries,
  ) => Map<String, RoleChatBackgroundDto>.unmodifiable({
    for (final entry in entries) entry.cardId: entry.background,
  });

  static RoleChatBackgroundDto? roleChatBackgroundFor(String cardId) =>
      roleChatBackgrounds.value[cardId];

  static bool isChatBackgroundPathInUse(String path) {
    final trimmed = path.trim();
    if (trimmed.isEmpty) return false;
    if (appearanceConfig.value.chatBgImagePath.trim() == trimmed) return true;
    return roleChatBackgrounds.value.values.any(
      (bg) => bg.chatBgImagePath.trim() == trimmed,
    );
  }

  static Future<void>? _roleWrites;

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

  static void _requireCard(String cardId) {
    if (characterCard(cardId) == null) throw StateError('未找到对应的角色卡');
  }

  static CharacterCardDto get activeCharacterCard {
    final PersonaLibraryDto lib = personaLibrary.value;
    for (final CharacterCardDto c in lib.cards) {
      if (c.id == lib.activeCardId) return c;
    }
    return lib.cards.isNotEmpty ? lib.cards.first : _defaultCharacterCard;
  }

  static String displayNameFor(String? cardId) {
    final card = cardId == null ? activeCharacterCard : characterCard(cardId);
    return card?.displayName ?? 'Luna';
  }

  static CharacterCardDto? characterCard(String id) {
    for (final card in personaLibrary.value.cards) {
      if (card.id == id) return card;
    }
    return null;
  }

  /// Creates or updates a structured Operit-inspired roleplay character card.
  static Future<PersonaLibraryDto> saveCharacterCardEntry(
    CharacterCardDto card, {
    bool setActive = true,
    bool existingOnly = false,
  }) => _writeRole(() async {
    await LunaRustBridge.ensureInitialized();
    if (existingOnly) _requireCard(card.id);
    if (LunaRustBridge._initialized) {
      final PersonaLibraryDto lib = await saveCharacterCard(
        card: card,
        setActive: setActive,
      );
      personaLibrary.value = lib;
      await LunaRustBridge._refreshActiveMemory();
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
      relationshipBaseline: card.relationshipBaseline.trim(),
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
        _LunaModelBridge._fallbackSlots[(id, scope)] =
            _LunaModelBridge._keySlot(scope, template);
      }
      _LunaModelBridge.textModelFor(id)
          .value = _LunaModelBridge.textModelFor(template)
          .value;
      _LunaModelBridge.imageModelFor(id)
          .value = _LunaModelBridge.imageModelFor(template)
          .value;
      nextCards.add(clean);
    }
    final String nextActiveId = setActive ? id : prev.activeCardId;
    final PersonaLibraryDto nextLib = PersonaLibraryDto(
      activeCardId: nextActiveId,
      cards: List<CharacterCardDto>.unmodifiable(nextCards),
    );
    return _publishFallbackPersona(nextLib);
  });

  static Future<void> importCharacterCardEntries(
    List<CharacterCardImportDto> cards,
  ) => _writeRole(() async {
    personaLibrary.value = await importCharacterCards(cards: cards);
  });

  /// Switches active roleplay character card.
  static Future<PersonaLibraryDto> selectCharacterCard(String cardId) =>
      _writeRole(() async {
        await LunaRustBridge.ensureInitialized();
        if (LunaRustBridge._initialized) {
          final PersonaLibraryDto lib = await selectActiveCharacterCard(
            cardId: cardId,
          );
          personaLibrary.value = lib;
          await LunaRustBridge._refreshActiveMemory();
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

  /// Deletes a non-default character card.
  static Future<PersonaLibraryDto> deleteCharacterCardEntry(String cardId) =>
      _writeRole(() async {
        await LunaRustBridge.ensureInitialized();
        final String? oldAvatarPath = characterCard(cardId)?.avatarPath;
        final String? oldBgPath = roleChatBackgrounds.value[cardId]?.chatBgImagePath;
        if (LunaRustBridge._initialized) {
          if (characterCard(cardId)?.isDefault == false) {
            _LunaMemoryBridge.cancelMemoryMaintenance(cardId: cardId);
          }
          try {
            return await deleteCharacterCard(cardId: cardId);
          } finally {
            // The card and model state are committed before SQLite cleanup.
            final library = loadPersonaLibrary();
            final nextBgs = _roleBackgroundMap(loadRoleChatBackgrounds());
            roleChatBackgrounds.value = nextBgs;
            if (!library.cards.any((card) => card.id == cardId)) {
              _LunaModelBridge._forgetCardModels(cardId);
              if (oldAvatarPath != null && oldAvatarPath.isNotEmpty) {
                unawaited(LunaChatStorage.deleteCharacterAvatar(oldAvatarPath));
              }
              if (oldBgPath != null &&
                  oldBgPath.isNotEmpty &&
                  !isChatBackgroundPathInUse(oldBgPath)) {
                unawaited(
                  LunaSecureVault.clearBackgroundImage(
                    'chat',
                    onlyPath: oldBgPath,
                  ),
                );
              }
            }
            personaLibrary.value = library;
            await LunaRustBridge._refreshActiveMemory();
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
          _LunaMemoryBridge._fallbackMemoryVaults.remove(cardId);
          _LunaModelBridge._forgetCardModels(cardId);
          if (roleChatBackgrounds.value.containsKey(cardId)) {
            final nextBgs = Map<String, RoleChatBackgroundDto>.from(
              roleChatBackgrounds.value,
            )..remove(cardId);
            roleChatBackgrounds.value =
                Map<String, RoleChatBackgroundDto>.unmodifiable(nextBgs);
          }
          if (oldAvatarPath != null && oldAvatarPath.isNotEmpty) {
            unawaited(LunaChatStorage.deleteCharacterAvatar(oldAvatarPath));
          }
          if (oldBgPath != null &&
              oldBgPath.isNotEmpty &&
              !isChatBackgroundPathInUse(oldBgPath)) {
            unawaited(
              LunaSecureVault.clearBackgroundImage('chat', onlyPath: oldBgPath),
            );
          }
        }
        final PersonaLibraryDto nextLib = PersonaLibraryDto(
          activeCardId: nextActive,
          cards: remaining,
        );
        return _publishFallbackPersona(nextLib);
      });

  static String sceneForCard(String cardId) =>
      characterCard(cardId)?.scene ?? '';

  static Future<SceneDraftResultDto> generateSceneDraft({
    String? cardId,
    required String name,
    required String description,
    required String characterSetting,
    String relationshipBaseline = '',
    required String chatStyle,
    required String currentScene,
    required String userHint,
    String? previousScene,
    int? requestId,
  }) async {
    await LunaRustBridge.ensureInitialized();
    final request = SceneDraftRequestDto(
      cardId: cardId,
      name: name,
      description: description,
      characterSetting: characterSetting,
      relationshipBaseline: relationshipBaseline,
      chatStyle: chatStyle,
      currentScene: currentScene,
      userHint: userHint,
      previousScene: previousScene,
    );
    if (LunaRustBridge.sceneWriterOverrideForTest case final override?) {
      return override(request);
    }
    if (!LunaRustBridge._initialized || !LunaRustBridge._modelApiReady) {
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

  static Future<PersonaDraftResultDto> generatePersonaDraft(
    PersonaDraftRequestDto request, {
    int? requestId,
  }) async {
    await LunaRustBridge.ensureInitialized();
    if (LunaRustBridge.personaWriterOverrideForTest case final override?) {
      return override(request);
    }
    if (!LunaRustBridge._initialized || !LunaRustBridge._modelApiReady) {
      return const PersonaDraftResultDto(
        ok: false,
        personaText: '',
        errorMessage: '请先配置文本模型后再使用 AI 帮写人设',
        usedModel: '',
      );
    }
    return generateCharacterPersonaDraft(
      request: request,
      apiKeyOverride: null,
      requestId: requestId,
    );
  }

  static Future<QuickPersonaDraftResultDto> quickCharacterDraft({
    String? cardId,
    required String name,
    required String ideaHint,
    String? previousSummary,
    int? requestId,
  }) async {
    await LunaRustBridge.ensureInitialized();
    final request = QuickPersonaDraftRequestDto(
      cardId: cardId,
      name: name,
      ideaHint: ideaHint,
      previousSummary: previousSummary,
    );
    if (LunaRustBridge.quickPersonaWriterOverrideForTest case final override?) {
      return override(request);
    }
    if (!LunaRustBridge._initialized || !LunaRustBridge._modelApiReady) {
      return const QuickPersonaDraftResultDto(
        ok: false,
        description: '',
        characterSetting: '',
        relationshipBaseline: '',
        scene: '',
        chatStyle: '',
        errorMessage: '请先配置文本模型后再使用一句话 AI 起草',
        usedModel: '',
      );
    }
    return generateQuickCharacterDraft(
      request: request,
      apiKeyOverride: null,
      requestId: requestId,
    );
  }

  static PersonaLibraryDto _publishFallbackPersona(PersonaLibraryDto nextLib) {
    personaLibrary.value = nextLib;
    final CharacterCardDto active = activeCharacterCard;
    _LunaMemoryBridge.activeCharacterMemory.value =
        _LunaMemoryBridge._fallbackMemoryFor(active.id, active.name);
    return nextLib;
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
      await LunaRustBridge.ensureInitialized();
      if (!LunaRustBridge._initialized) return nextConfig;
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
        if (revision == _appearanceRevision && LunaRustBridge._initialized) {
          appearanceConfig.value = loadAppearanceConfig();
        }
        throw error;
      },
    );
  }

  static Future<void> _roleBackgroundWrites = Future<void>.value();
  static int _roleBackgroundRevision = 0;

  static RoleChatBackgroundDto? _sanitizeRoleBackground(
    RoleChatBackgroundDto? raw,
  ) {
    if (raw == null) return null;
    final path = raw.chatBgImagePath.trim();
    if (path.isNotEmpty) {
      return RoleChatBackgroundDto(
        chatBgColor: 0,
        chatBgImagePath: path,
        chatWallpaperSeed: raw.chatWallpaperSeed == 0
            ? 0
            : (raw.chatWallpaperSeed | 0xFF000000),
      );
    }
    if (raw.chatBgColor != 0) {
      return RoleChatBackgroundDto(
        chatBgColor: raw.chatBgColor | 0xFF000000,
        chatBgImagePath: '',
        chatWallpaperSeed: 0,
      );
    }
    return null;
  }

  static Future<RoleChatBackgroundDto?> updateRoleChatBackground(
    String cardId,
    RoleChatBackgroundDto? background,
  ) {
    final clean = _sanitizeRoleBackground(background);
    final revision = ++_roleBackgroundRevision;
    final prev = roleChatBackgrounds.value;
    final optimistic = Map<String, RoleChatBackgroundDto>.from(prev);
    if (clean == null) {
      optimistic.remove(cardId);
    } else {
      optimistic[cardId] = clean;
    }
    roleChatBackgrounds.value =
        Map<String, RoleChatBackgroundDto>.unmodifiable(optimistic);

    final saved = _roleBackgroundWrites.then((_) async {
      await LunaRustBridge.ensureInitialized();
      if (!LunaRustBridge._initialized) {
        _requireCard(cardId);
        return roleChatBackgrounds.value;
      }
      final entries = await saveRoleChatBackground(
        cardId: cardId,
        background: clean,
      );
      return _roleBackgroundMap(entries);
    });
    _roleBackgroundWrites = saved.then<void>(
      (_) {},
      onError: (Object _, StackTrace _) {},
    );
    return saved.then(
      (map) {
        if (revision == _roleBackgroundRevision) {
          roleChatBackgrounds.value = map;
        }
        return map[cardId];
      },
      onError: (Object error, StackTrace trace) {
        if (revision == _roleBackgroundRevision) {
          roleChatBackgrounds.value = LunaRustBridge._initialized
              ? _roleBackgroundMap(loadRoleChatBackgrounds())
              : prev;
        }
        throw error;
      },
    );
  }
}
