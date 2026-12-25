import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import 'package:luna/services/luna_voice.dart';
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
import 'package:luna/src/rust/api/stickers.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_appearance.dart';

part 'rust_bridge/luna_models_bridge.dart';
part 'rust_bridge/luna_profile_bridge.dart';
part 'rust_bridge/luna_chat_bridge.dart';
part 'rust_bridge/luna_memory_bridge.dart';

/// Bridges Flutter UI interactions with Luna's Rust core (`rust_lib_luna`)
/// over `flutter_rust_bridge` and coordinates Android Keystore
/// secret loading without ever persisting API keys in plaintext.
class LunaRustBridge {
  const LunaRustBridge._();

  static bool _initialized = false;
  static bool _memoryStorageReady = false;
  static bool _modelApiReady = false;

  static bool get hasMemoryStorage => _initialized && _memoryStorageReady;
  static bool get hasNativeEngine => _initialized;

  static bool get hasBackgroundSyncSource =>
      hasMemoryStorage ||
      listInboxEventsOverrideForTest != null ||
      listActiveDetachedJobsOverrideForTest != null;
  static Future<void>? _initInFlight;
  static final Completer<void> _appearanceReady = Completer<void>();
  static String _status = 'uninitialized';

  @visibleForTesting
  static Future<SceneDraftResultDto> Function(SceneDraftRequestDto request)?
  sceneWriterOverrideForTest;

  @visibleForTesting
  static Future<PersonaDraftResultDto> Function(PersonaDraftRequestDto request)?
  personaWriterOverrideForTest;

  @visibleForTesting
  static Future<QuickPersonaDraftResultDto> Function(
    QuickPersonaDraftRequestDto request,
  )?
  quickPersonaWriterOverrideForTest;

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
  static void resetProactiveTestOverrides() {
    sceneWriterOverrideForTest = null;
    personaWriterOverrideForTest = null;
    quickPersonaWriterOverrideForTest = null;
    listInboxEventsOverrideForTest = null;
    ackInboxEventsOverrideForTest = null;
    listActiveDetachedJobsOverrideForTest = null;
    _LunaChatBridge._fallbackProactive.clear();
    _LunaChatBridge.proactiveConfigs.value = const <LunaProactiveRoleConfig>[];
  }

  static Future<void> Function(String cardId)? syncHistoryBeforeMemoryRefresh;

  static String get status => _status;

  @visibleForTesting
  static VoidCallback useMockMemoryApi(RustLibApi api) {
    RustLib.initMock(api: api);
    _initialized = true;
    _memoryStorageReady = true;
    _LunaProfileBridge._appearanceWrites = Future<void>.value();
    _LunaProfileBridge._appearanceRevision = 0;
    _LunaProfileBridge._roleBackgroundWrites = Future<void>.value();
    _LunaProfileBridge._roleBackgroundRevision = 0;
    _LunaProfileBridge.roleChatBackgrounds.value =
        const <String, RoleChatBackgroundDto>{};
    return () {
      _memoryStorageReady = false;
      _initialized = false;
      _LunaProfileBridge._appearanceWrites = Future<void>.value();
      _LunaProfileBridge._appearanceRevision = 0;
      _LunaProfileBridge._roleBackgroundWrites = Future<void>.value();
      _LunaProfileBridge._roleBackgroundRevision = 0;
      _LunaProfileBridge.roleChatBackgrounds.value =
          const <String, RoleChatBackgroundDto>{};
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
        _readVault(_LunaModelBridge._textModelKeys),
        _readVault(_LunaModelBridge._imageModelKeys),
        LunaVoice.restore(),
      ).wait;
      _LunaProfileBridge.appearanceConfig.value = loadAppearanceConfig();
      _LunaProfileBridge.personaLibrary.value = loadPersonaLibrary();
      _LunaProfileBridge.roleChatBackgrounds.value =
          _LunaProfileBridge._roleBackgroundMap(loadRoleChatBackgrounds());
      _appearanceReady.complete();

      await secrets;
      for (final card in _LunaProfileBridge.personaLibrary.value.cards) {
        _LunaModelBridge._refreshModels(card.id);
      }
      _status = engineStatus();
      _initialized = true;
      if (_memoryStorageReady) {
        unawaited(_finishPendingCardDeletions());
        unawaited(_LunaChatBridge.loadProactiveConfigs());
        unawaited(LunaBackgroundBridge.syncAllProactiveSchedules());
      }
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
      await _LunaMemoryBridge.loadMemoryVault();
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.memoryReadFailed);
    }
  }

  static Future<void> _finishPendingCardDeletions() async {
    try {
      await finishPendingCharacterDeletions();
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.memoryWriteFailed);
    }
  }

  static int? beginRequest() => _initialized ? startLunaRequest() : null;
  static String get requestProcessId => lunaRequestProcessId();

  static void cancelRequest(int? id) {
    if (id != null) cancelLunaRequest(id: id);
  }

  static const textModelFor = _LunaModelBridge.textModelFor;
  static ValueNotifier<ProviderConfigDto> get providerConfig =>
      _LunaModelBridge.providerConfig;
  static const imageModelFor = _LunaModelBridge.imageModelFor;
  static const connectionTestFor = _LunaModelBridge.connectionTestFor;
  static const modelKeyPool = _LunaModelBridge.modelKeyPool;
  static const modelKeySelection = _LunaModelBridge.modelKeySelection;
  static const loadModelKeys = _LunaModelBridge.loadModelKeys;
  static const saveModelKey = _LunaModelBridge.saveModelKey;
  static const selectModelKey = _LunaModelBridge.selectModelKey;
  static const removeModelKey = _LunaModelBridge.removeModelKey;
  static const resolveModelKeyOverride =
      _LunaModelBridge.resolveModelKeyOverride;
  static const isLiveProviderReadyFor = _LunaModelBridge.isLiveProviderReadyFor;
  static const isImageProviderReadyFor =
      _LunaModelBridge.isImageProviderReadyFor;
  static const protocolDefaultBaseUrl = _LunaModelBridge.protocolDefaultBaseUrl;
  static const reasoningEffortLabel = _LunaModelBridge.reasoningEffortLabel;
  static const validateEndpoint = _LunaModelBridge.validateEndpoint;
  static const saveCustomizeConfig = _LunaModelBridge.saveCustomizeConfig;
  static const fetchModels = _LunaModelBridge.fetchModels;
  static const testConnection = _LunaModelBridge.testConnection;
  static const imageProtocolDefaultBaseUrl =
      _LunaModelBridge.imageProtocolDefaultBaseUrl;
  static const imageProtocolShortLabel =
      _LunaModelBridge.imageProtocolShortLabel;
  static const imageQualityLabel = _LunaModelBridge.imageQualityLabel;
  static const validateImageEndpoint = _LunaModelBridge.validateImageEndpoint;
  static const saveImageConfiguration = _LunaModelBridge.saveImageConfiguration;
  static const fetchImageModelsList = _LunaModelBridge.fetchImageModelsList;
  static const testImageConnection = _LunaModelBridge.testImageConnection;

  static final personaLibrary = _LunaProfileBridge.personaLibrary;
  static String get defaultCharacterCardId =>
      _LunaProfileBridge.defaultCharacterCardId;
  static final appearanceConfig = _LunaProfileBridge.appearanceConfig;
  static final roleChatBackgrounds = _LunaProfileBridge.roleChatBackgrounds;
  static const roleChatBackgroundFor =
      _LunaProfileBridge.roleChatBackgroundFor;
  static const isChatBackgroundPathInUse =
      _LunaProfileBridge.isChatBackgroundPathInUse;
  static CharacterCardDto get activeCharacterCard =>
      _LunaProfileBridge.activeCharacterCard;
  static const displayNameFor = _LunaProfileBridge.displayNameFor;
  static const characterCard = _LunaProfileBridge.characterCard;
  static const saveCharacterCardEntry =
      _LunaProfileBridge.saveCharacterCardEntry;
  static const importCharacterCardEntries =
      _LunaProfileBridge.importCharacterCardEntries;
  static const selectCharacterCard = _LunaProfileBridge.selectCharacterCard;
  static const deleteCharacterCardEntry =
      _LunaProfileBridge.deleteCharacterCardEntry;
  static const sceneForCard = _LunaProfileBridge.sceneForCard;
  static const generateSceneDraft = _LunaProfileBridge.generateSceneDraft;
  static const generatePersonaDraft = _LunaProfileBridge.generatePersonaDraft;
  static const generateQuickCharacterDraft =
      _LunaProfileBridge.quickCharacterDraft;
  static const updateAppearance = _LunaProfileBridge.updateAppearance;
  static const updateRoleChatBackground =
      _LunaProfileBridge.updateRoleChatBackground;

  static final proactiveConfigs = _LunaChatBridge.proactiveConfigs;
  static const proactiveConfigFor = _LunaChatBridge.proactiveConfigFor;
  static const loadProactiveConfigs = _LunaChatBridge.loadProactiveConfigs;
  static const setRoleQuiet = _LunaChatBridge.setRoleQuiet;
  static const setRoleProactiveEnabled =
      _LunaChatBridge.setRoleProactiveEnabled;
  static const recordUserMessageActivity =
      _LunaChatBridge.recordUserMessageActivity;
  static const listPendingBackgroundInboxEvents =
      _LunaChatBridge.listPendingBackgroundInboxEvents;
  static const ackBackgroundInboxEvents =
      _LunaChatBridge.ackBackgroundInboxEvents;
  static const listRustActiveDetachedJobs =
      _LunaChatBridge.listRustActiveDetachedJobs;
  static const generateImage = _LunaChatBridge.generateImage;
  static const sendLiveChatMessage = _LunaChatBridge.sendLiveChatMessage;
  static const formatDeviceLocalTime = _LunaChatBridge.formatDeviceLocalTime;

  static final activeCharacterMemory = _LunaMemoryBridge.activeCharacterMemory;
  static const beginMemoryRequest = _LunaMemoryBridge.beginMemoryRequest;
  static const finishMemoryRequest = _LunaMemoryBridge.finishMemoryRequest;
  static const cancelMemoryMaintenance =
      _LunaMemoryBridge.cancelMemoryMaintenance;
  static const countMemoryEntries = _LunaMemoryBridge.countMemoryEntries;
  static const countMemorySummary = _LunaMemoryBridge.countMemorySummary;
  static const resolveMemoryPendingReview =
      _LunaMemoryBridge.resolveMemoryPendingReview;
  static const loadGroupMemoryVault = _LunaMemoryBridge.loadGroupMemoryVault;
  static const loadMemoryDetail = _LunaMemoryBridge.loadMemoryDetail;
  static const updateMemoryAudience = _LunaMemoryBridge.updateMemoryAudience;
  static const removeGroupLore = _LunaMemoryBridge.removeGroupLore;
  static const removeGroupRelation = _LunaMemoryBridge.removeGroupRelation;
  static const searchDmMessages = _LunaMemoryBridge.searchDmMessages;
  static const conversationMemoryCheckpoint =
      _LunaMemoryBridge.conversationMemoryCheckpoint;
  static const syncMemoryHistory = _LunaMemoryBridge.syncMemoryHistory;
  static const syncIndexedRetractions =
      _LunaMemoryBridge.syncIndexedRetractions;
  static const reconcileStoredMemory = _LunaMemoryBridge.reconcileStoredMemory;
  static const deleteMemoryHistory = _LunaMemoryBridge.deleteMemoryHistory;
  static const observeMemory = _LunaMemoryBridge.observeMemory;
  static const reflectMemory = _LunaMemoryBridge.reflectMemory;
  static const loadMemoryVault = _LunaMemoryBridge.loadMemoryVault;
  static const saveMemoryEntry = _LunaMemoryBridge.saveMemoryEntry;
  static const toggleMemoryPin = _LunaMemoryBridge.toggleMemoryPin;
  static const setMemoryArchived = _LunaMemoryBridge.setMemoryArchived;
  static const removeRecentMemoryBackground =
      _LunaMemoryBridge.removeRecentMemoryBackground;
  static const removeMemoryEntry = _LunaMemoryBridge.removeMemoryEntry;
  static const saveMemorySummary = _LunaMemoryBridge.saveMemorySummary;
  static const wipeCharacterMemory = _LunaMemoryBridge.wipeCharacterMemory;
  static const regenerateMemorySummary =
      _LunaMemoryBridge.regenerateMemorySummary;
}
