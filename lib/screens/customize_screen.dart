import 'package:luna/screens/voice_model_screen.dart';
import 'package:luna/services/luna_voice.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/model_config_controls.dart';
import 'package:luna/widgets/luna_text_menu.dart';
import 'package:luna/screens/image_model_screen.dart';
import 'package:luna/services/luna_model_keys.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_model_key_island.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_surface.dart';

/// Opens the text and image model settings for one character card.
class CustomizeScreen extends StatefulWidget {
  const CustomizeScreen({super.key, this.cardId});

  final String? cardId;

  static const Key screenKey = Key('luna_customize_screen');
  static const Key backButtonKey = Key('luna_customize_back');
  static const Key textModelEntryKey = Key('luna_customize_text_model_entry');
  static const Key imageModelEntryKey = Key('luna_customize_image_model_entry');
  static const Key textScreenKey = Key('luna_text_model_screen');
  static const Key textBackButtonKey = Key('luna_text_model_back');

  static const Key saveButtonKey = Key('luna_customize_save');
  static const Key baseUrlFieldKey = Key('luna_customize_base_url');
  static const Key apiKeyFieldKey = Key('luna_customize_api_key');
  static const Key fetchModelsButtonKey = Key('luna_customize_fetch_models');
  static const Key testConnectionButtonKey = Key('luna_customize_test_conn');
  static const Key primaryModelRowKey = Key('luna_customize_primary_model');
  static const Key contextLengthFieldKey = Key('luna_customize_context_length');
  static const Key contextThresholdFieldKey = Key(
    'luna_customize_context_threshold',
  );

  static const List<({String label, int tokens})> contextPresets =
      <({String label, int tokens})>[
        (label: '16K', tokens: 16384),
        (label: '32K', tokens: 32768),
        (label: '64K', tokens: 65536),
        (label: '128K', tokens: 131072),
        (label: '256K', tokens: 262144),
        (label: '512K', tokens: 524288),
        (label: '1M', tokens: 1048576),
      ];

  static const List<ReasoningEffort> reasoningEfforts = <ReasoningEffort>[
    ReasoningEffort.off,
    ReasoningEffort.low,
    ReasoningEffort.medium,
    ReasoningEffort.high,
    ReasoningEffort.xHigh,
    ReasoningEffort.max,
  ];

  @override
  State<CustomizeScreen> createState() => _CustomizeHubState();
}

class _CustomizeHubState extends State<CustomizeScreen> {
  late final _cardId = widget.cardId ?? LunaRustBridge.activeCharacterCard.id;
  final ScrollController _scrollController = ScrollController();

  @override
  void dispose() {
    _scrollController.dispose();
    super.dispose();
  }

  void _push(Widget page) {
    HapticFeedback.selectionClick();
    Navigator.of(context)
        .push<void>(LunaGlassPageRoute<void>(builder: (_) => page));
  }

  Widget _modelEntry({
    required Key key,
    required String title,
    required String model,
    required Widget Function(Color) icon,
    required Widget page,
    required double rimAngle,
  }) => LunaSurface(
    borderRadius: prism.AppCorner.xl,
    rimIntensity: 0.62,
    frostStrength: 0.38,
    rimAngleRad: rimAngle,
    child: LunaSettingsRow(
      rowKey: key,
      icon: icon,
      title: title,
      trailingText: model.isEmpty ? '未配置' : model,
      wrapValue: model.isNotEmpty,
      verticalPadding: 18,
      onTap: () => _push(page),
    ),
  );

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder<ProviderConfigDto>(
      valueListenable: LunaRustBridge.textModelFor(_cardId),
      builder: (BuildContext context, ProviderConfigDto textCfg, _) {
        return ValueListenableBuilder<ImageProviderConfigDto>(
          valueListenable: LunaRustBridge.imageModelFor(_cardId),
          builder: (BuildContext context, ImageProviderConfigDto imageCfg, _) {
            return LunaSettingsPage(
              adaptiveGlass: true,
              screenKey: CustomizeScreen.screenKey,
              controller: _scrollController,
              header: LunaGlassPageHeader(
                title: '模型',
                backButtonKey: CustomizeScreen.backButtonKey,
                backRimAngleRad: -0.28,
                onBack: () => Navigator.of(context).maybePop(),
              ),
              buildChildren: (context) => [
                Padding(
                  padding: const EdgeInsets.fromLTRB(6, 0, 6, 12),
                  child: Text(
                    '当前为「${LunaRustBridge.displayNameFor(_cardId)}」的独立模型配置',
                    style: TextStyle(
                      color: LunaSurface.isStandardOf(context)
                          ? prism.Theme.of(context).colorScheme.onSurfaceVariant
                          : LunaBackdropStyle.pageForegroundOf(
                              context,
                            ).withValues(alpha: 0.65),
                      fontSize: 12.8,
                      height: 1.4,
                    ),
                  ),
                ),
                _modelEntry(
                  key: CustomizeScreen.textModelEntryKey,
                  title: '文本模型',
                  model: textCfg.primaryModel,
                  icon: (color) => LunaGlyph.customize(size: 20, color: color),
                  page: TextModelConfigScreen(cardId: _cardId),
                  rimAngle: -0.36,
                ),
                const SizedBox(height: 16.0),
                _modelEntry(
                  key: CustomizeScreen.imageModelEntryKey,
                  title: '生图模型',
                  model: imageCfg.primaryModel,
                  icon: (color) => LunaGlyph.photo(size: 20, color: color),
                  page: ImageModelConfigScreen(cardId: _cardId),
                  rimAngle: 0.32,
                ),
                const SizedBox(height: 16),
                ValueListenableBuilder(
                  valueListenable: LunaVoice.config,
                  builder: (context, config, _) => _modelEntry(
                    key: const Key('luna_voice_model_entry'),
                    title: '语音模型',
                    model: config?.label ?? '',
                    icon: (color) =>
                        LunaGlyph.voiceWave(size: 20, color: color),
                    page: VoiceModelScreen(cardId: _cardId),
                    rimAngle: -.18,
                  ),
                ),
              ],
            );
          },
        );
      },
    );
  }
}

/// Per-character text model configuration.
class TextModelConfigScreen extends StatefulWidget {
  const TextModelConfigScreen({super.key, this.cardId, this.fromChat = false});

  final bool fromChat;

  final String? cardId;

  @override
  State<TextModelConfigScreen> createState() => _CustomizeScreenState();
}

class _CustomizeScreenState extends State<TextModelConfigScreen>
    with TickerProviderStateMixin, ModelPickerState<TextModelConfigScreen> {
  final ScrollController _scrollController = ScrollController();
  late final _cardId = widget.cardId ?? LunaRustBridge.activeCharacterCard.id;
  late final TextEditingController _baseUrlController;
  late final TextEditingController _apiKeyController;
  late final TextEditingController _contextLengthController;
  late final TextEditingController _contextThresholdController;
  late final Listenable _pageTransformRepaint;

  late ApiProtocol _protocol;
  late String _primaryModel;
  late List<ModelCatalogEntry> _models;
  late int _contextLength;
  late int _contextThreshold;
  late ReasoningEffort _reasoningEffort;
  bool _thresholdFollows80Percent = true;
  bool _syncingContextControllers = false;
  bool _isSaving = false;
  bool _isFetchingModels = false;
  bool _isTestingConnection = false;
  bool _dirty = false;
  bool _advanced = false;

  late EndpointValidationDto _endpointCheck;
  final _draftKey = DraftEndpointKeyBinding();

  @override
  void initState() {
    super.initState();
    final ProviderConfigDto initial = LunaRustBridge.textModelFor(_cardId)
        .value;
    _protocol = initial.protocol;
    _primaryModel = initial.primaryModel;
    _models = List<ModelCatalogEntry>.from(initial.models);
    _contextLength = initial.contextLength;
    _contextThreshold = initial.contextThreshold;
    _reasoningEffort = initial.reasoningEffort;
    final int expected80 = (_contextLength * 80) ~/ 100;
    _thresholdFollows80Percent = (_contextThreshold - expected80).abs() <= 4;
    LunaRustBridge.connectionTestFor(_cardId)
        .addListener(_connectionTestChanged);

    _baseUrlController = TextEditingController(text: initial.baseUrl)
      ..addListener(_handleBaseUrlChanged);
    _apiKeyController = TextEditingController();
    _contextLengthController = TextEditingController(
      text: _contextLength.toString(),
    )..addListener(_handleContextLengthTyped);
    _contextThresholdController = TextEditingController(
      text: _contextThreshold.toString(),
    )..addListener(_handleContextThresholdTyped);

    _endpointCheck = _validateBaseUrl();

    _pageTransformRepaint = Listenable.merge(<Listenable>[
      _scrollController,
      modelPickerMotion,
    ]);
  }

  @override
  void dispose() {
    dismissLunaToast();
    _scrollController.dispose();
    _baseUrlController
      ..removeListener(_handleBaseUrlChanged)
      ..dispose();
    _apiKeyController.dispose();
    LunaRustBridge.connectionTestFor(_cardId)
        .removeListener(_connectionTestChanged);
    _contextLengthController
      ..removeListener(_handleContextLengthTyped)
      ..dispose();
    _contextThresholdController
      ..removeListener(_handleContextThresholdTyped)
      ..dispose();
    super.dispose();
  }

  void _haptic() => HapticFeedback.selectionClick();

  void _connectionTestChanged() => setState(() {});

  EndpointValidationDto _validateBaseUrl() => validateModelEndpoint(
    _protocol,
    _baseUrlController,
    LunaRustBridge.validateEndpoint,
  );

  void _handleBaseUrlChanged() {
    final EndpointValidationDto next = _validateBaseUrl();
    final bool clearedDraftKey = _draftKey.retainIfSameOrigin(next);
    setState(() {
      _endpointCheck = next;
      _dirty = true;
    });
    if (clearedDraftKey && mounted) {
      showLunaToast(context, '接口地址已变更，请重新选择或输入密钥');
    }
  }

  void _handleContextLengthTyped() {
    if (_syncingContextControllers) return;
    final int? parsed = int.tryParse(_contextLengthController.text.trim());
    if (parsed == null || parsed <= 0) return;
    final int clampedLen = parsed.clamp(4096, 4194304);
    final int nextThreshold = _thresholdFollows80Percent
        ? (clampedLen * 80) ~/ 100
        : _contextThreshold.clamp(1024, clampedLen);
    setState(() {
      _contextLength = clampedLen;
      _contextThreshold = nextThreshold;
      _dirty = true;
    });
    _syncingContextControllers = true;
    _contextThresholdController.text = nextThreshold.toString();
    _syncingContextControllers = false;
  }

  void _handleContextThresholdTyped() {
    if (_syncingContextControllers) return;
    final int? parsed = int.tryParse(_contextThresholdController.text.trim());
    if (parsed == null || parsed <= 0) return;
    final int clamped = parsed.clamp(1024, _contextLength);
    final int expected80 = (_contextLength * 80) ~/ 100;
    setState(() {
      _contextThreshold = clamped;
      _thresholdFollows80Percent = (clamped - expected80).abs() <= 4;
      _dirty = true;
    });
  }

  void _selectContextPreset(int tokens) {
    _haptic();
    final int nextThreshold = _thresholdFollows80Percent
        ? (tokens * 80) ~/ 100
        : _contextThreshold.clamp(1024, tokens);
    _syncingContextControllers = true;
    _contextLengthController.text = tokens.toString();
    _contextThresholdController.text = nextThreshold.toString();
    _syncingContextControllers = false;
    setState(() {
      _contextLength = tokens;
      _contextThreshold = nextThreshold;
      _dirty = true;
    });
  }

  void _resetThresholdTo80Percent() {
    _haptic();
    final int nextThreshold = (_contextLength * 80) ~/ 100;
    _syncingContextControllers = true;
    _contextThresholdController.text = nextThreshold.toString();
    _syncingContextControllers = false;
    setState(() {
      _contextThreshold = nextThreshold;
      _thresholdFollows80Percent = true;
      _dirty = true;
    });
  }

  int get _thresholdPercent => _contextLength > 0
      ? ((_contextThreshold * 100) / _contextLength).round()
      : 80;

  void _selectProtocol(ApiProtocol nextProtocol) => selectModelProtocol(
    current: _protocol,
    next: nextProtocol,
    controller: _baseUrlController,
    defaultUrl: LunaRustBridge.protocolDefaultBaseUrl,
    onSelect: (protocol) => setState(() => _protocol = protocol),
    revalidate: _handleBaseUrlChanged,
  );

  bool get _matchesSavedEndpoint {
    final saved = LunaRustBridge.textModelFor(_cardId).value;
    return _endpointCheck.isValid &&
        saved.protocol == _protocol &&
        saved.baseUrl == _endpointCheck.normalizedBaseUrl;
  }

  EndpointValidationDto? _validatedEndpoint() {
    final check = _validateBaseUrl();
    return confirmModelEndpoint(
          context,
          check,
          onInvalid: () => setState(() => _endpointCheck = check),
        )
        ? check
        : null;
  }

  Future<void> _save() async {
    if (_isFetchingModels || _isTestingConnection || _isSaving) return;
    FocusManager.instance.primaryFocus?.unfocus();
    if (widget.fromChat && _primaryModel.trim().isEmpty) {
      setModelPickerOpen(true);
      showLunaToast(context, '请选择聊天模型');
      return;
    }
    final saved = await _persistCurrentConfig(showToast: !widget.fromChat);
    if (!mounted || !saved || !widget.fromChat) return;
    if (!LunaRustBridge.isLiveProviderReadyFor(_cardId)) {
      showLunaToast(context, '请选择聊天模型', isError: true);
      return;
    }
    if (ModalRoute.of(context)?.isCurrent == true) Navigator.of(context).pop();
  }

  Future<bool> _persistCurrentConfig({
    bool showToast = true,
    EndpointValidationDto? validatedEndpoint,
  }) async {
    if (_isSaving) return false;
    final check = validatedEndpoint ?? _validatedEndpoint();
    if (check == null) return false;

    setState(() => _isSaving = true);
    try {
      final String enteredKey = _apiKeyController.text.trim();
      final ProviderConfigDto saved = await LunaRustBridge.saveCustomizeConfig(
        cardId: _cardId,
        protocol: _protocol,
        baseUrl: check.normalizedBaseUrl,
        primaryModel: _primaryModel,
        models: _models,
        contextLength: _contextLength,
        contextThreshold: _contextThreshold,
        reasoningEffort: _reasoningEffort,
        newApiKey: enteredKey.isNotEmpty ? enteredKey : null,
      );
      if (!mounted) return false;
      _apiKeyController.clear();
      _draftKey.clear();
      if (_baseUrlController.text.trim() != saved.baseUrl) {
        _baseUrlController.text = saved.baseUrl;
      }
      _syncingContextControllers = true;
      _contextLengthController.text = saved.contextLength.toString();
      _contextThresholdController.text = saved.contextThreshold.toString();
      _syncingContextControllers = false;
      setState(() {
        _protocol = saved.protocol;
        _primaryModel = saved.primaryModel;
        _models = List<ModelCatalogEntry>.from(saved.models);
        _contextLength = saved.contextLength;
        _contextThreshold = saved.contextThreshold;
        _reasoningEffort = saved.reasoningEffort;
        _dirty = false;
        _endpointCheck = LunaRustBridge.validateEndpoint(
          protocol: _protocol,
          rawBaseUrl: saved.baseUrl,
        );
      });
      if (showToast) {
        showLunaToast(context, '已保存');
      }
      return true;
    } catch (error) {
      if (mounted) {
        showLunaToast(context, '$error', isError: true);
      }
      return false;
    } finally {
      if (mounted) {
        setState(() => _isSaving = false);
      }
    }
  }

  ({
    ApiProtocol protocol,
    String baseUrl,
    bool savedEndpoint,
    String enteredKey,
    String? draftKeySlot,
    Future<bool>? pendingSave,
  })?
  _prepareEndpointRequest() {
    _haptic();
    FocusManager.instance.primaryFocus?.unfocus();
    final check = _validatedEndpoint();
    if (check == null) return null;

    final protocol = _protocol;
    final savedEndpoint = _matchesSavedEndpoint;
    final enteredKey = _apiKeyController.text.trim();
    return (
      protocol: protocol,
      baseUrl: check.normalizedBaseUrl,
      savedEndpoint: savedEndpoint,
      enteredKey: enteredKey,
      draftKeySlot: savedEndpoint || enteredKey.isNotEmpty
          ? null
          : _draftKey.authorizedSlotFor(check),
      pendingSave: savedEndpoint && (enteredKey.isNotEmpty || _dirty)
          ? _persistCurrentConfig(showToast: false, validatedEndpoint: check)
          : null,
    );
  }

  Future<({bool ok, String? overrideKey})> _resolveRequestKey({
    required bool savedEndpoint,
    required String enteredKey,
    required String? draftKeySlot,
  }) async {
    if (savedEndpoint) return (ok: true, overrideKey: null);
    if (enteredKey.isNotEmpty) return (ok: true, overrideKey: enteredKey);
    if (draftKeySlot == null) return (ok: true, overrideKey: null);
    try {
      final secret = await LunaRustBridge.resolveModelKeyOverride(
        LunaModelKeyScope.text,
        _cardId,
        draftKeySlot,
      );
      return (ok: true, overrideKey: secret);
    } catch (_) {
      if (mounted) {
        showLunaToast(context, '无法读取已保存密钥', isError: true);
      }
      return (ok: false, overrideKey: null);
    }
  }

  Future<void> _handleFetchModels() async {
    if (_isFetchingModels || _isSaving) return;
    final request = _prepareEndpointRequest();
    if (request == null) return;
    final (
      :protocol,
      :baseUrl,
      :savedEndpoint,
      :enteredKey,
      :draftKeySlot,
      :pendingSave,
    ) = request;
    if (pendingSave != null && (!await pendingSave || !mounted)) return;

    setState(() => _isFetchingModels = true);
    final pickerWasOpen = isModelPickerOpen;
    try {
      final keyResult = await _resolveRequestKey(
        savedEndpoint: savedEndpoint,
        enteredKey: enteredKey,
        draftKeySlot: draftKeySlot,
      );
      if (!keyResult.ok ||
          !mounted ||
          _protocol != protocol ||
          _endpointCheck.normalizedBaseUrl != baseUrl) {
        return;
      }
      final FetchModelsResultDto result = await LunaRustBridge.fetchModels(
        cardId: _cardId,
        protocol: protocol,
        baseUrl: baseUrl,
        apiKeyOverride: keyResult.overrideKey,
      );
      if (!mounted ||
          _protocol != protocol ||
          _endpointCheck.normalizedBaseUrl != baseUrl) {
        return;
      }
      if (result.ok) {
        setState(() {
          _models = mergeModelCatalog(
            _models,
            result.models,
            preferManual: false,
          );
          _dirty |= !savedEndpoint;
        });
        showLunaToast(context, result.message);
        if (!pickerWasOpen && _models.isNotEmpty) setModelPickerOpen(true);
      } else {
        showLunaToast(context, result.message, isError: true);
      }
    } finally {
      if (mounted) {
        setState(() => _isFetchingModels = false);
      }
    }
  }

  Future<void> _handleTestConnection() async {
    if (_isTestingConnection || _isSaving) return;
    final request = _prepareEndpointRequest();
    if (request == null) return;
    final (
      :protocol,
      :baseUrl,
      :savedEndpoint,
      :enteredKey,
      :draftKeySlot,
      :pendingSave,
    ) = request;
    if (pendingSave != null && (!await pendingSave || !mounted)) return;

    setState(() => _isTestingConnection = true);
    try {
      final keyResult = await _resolveRequestKey(
        savedEndpoint: savedEndpoint,
        enteredKey: enteredKey,
        draftKeySlot: draftKeySlot,
      );
      if (!keyResult.ok ||
          !mounted ||
          _protocol != protocol ||
          _endpointCheck.normalizedBaseUrl != baseUrl) {
        return;
      }
      await LunaRustBridge.testConnection(
        cardId: _cardId,
        protocol: protocol,
        baseUrl: baseUrl,
        primaryModel: _primaryModel,
        apiKeyOverride: keyResult.overrideKey,
      );
    } finally {
      if (mounted) {
        setState(() => _isTestingConnection = false);
      }
    }
  }

  Future<void> _selectReasoningEffort(ReasoningEffort next) async {
    if (_reasoningEffort == next) return;
    _haptic();
    setState(() {
      _reasoningEffort = next;
      _dirty = true;
    });
    if (_matchesSavedEndpoint) {
      await _persistCurrentConfig(showToast: false);
    }
  }

  Future<void> _selectPrimaryModel(String modelId) async {
    _haptic();
    setModelPickerOpen(false);
    if (_primaryModel == modelId) return;
    setState(() {
      _primaryModel = modelId;
      _dirty = true;
    });
    if (_matchesSavedEndpoint) await _persistCurrentConfig(showToast: false);
  }

  Future<void> _deleteCatalogModel(String modelId) async {
    _haptic();
    setState(() {
      _models = _models.where((model) => model.id != modelId).toList();
      if (_primaryModel == modelId) _primaryModel = '';
      _dirty = true;
    });
    if (_matchesSavedEndpoint) await _persistCurrentConfig(showToast: false);
  }

  Widget _buildModelCard(BuildContext context, Color accent) {
    final busy = _isSaving || _isFetchingModels || _isTestingConnection;
    return LunaSurface(
      borderRadius: prism.AppCorner.xl,
      rimIntensity: .62,
      frostStrength: .39,
      rimAngleRad: .72,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          LunaModelPicker(
            rowKey: CustomizeScreen.primaryModelRowKey,
            motion: modelPickerMotion,
            expanded: isModelPickerOpen,
            primaryModel: _primaryModel,
            models: _models,
            accent: accent,
            filledGlyph: true,
            onToggle: toggleModelPicker,
            onSelect: busy ? null : _selectPrimaryModel,
            onDelete: busy ? null : _deleteCatalogModel,
            onFetch: busy ? null : _handleFetchModels,
          ),
          if (widget.fromChat) ...[
            const LunaGlassCardDivider(indent: 50),
            Semantics(
              expanded: _advanced,
              child: LunaSettingsRow(
                icon: (color) => LunaGlyph.customize(color: color),
                title: '高级设置',
                showChevron: false,
                trailing: AnimatedRotation(
                  turns: _advanced ? .5 : 0,
                  duration: LunaGlassMotion.shortDuration(context),
                  child: LunaGlyph.expand(
                    color: LunaBackdropStyle.glassForegroundOf(context),
                  ),
                ),
                onTap: () => setState(() => _advanced = !_advanced),
              ),
            ),
          ],
          LunaGlassReveal(
            child: !widget.fromChat || _advanced
                ? _thinking(context, accent)
                : null,
          ),
        ],
      ),
    );
  }

  Widget _thinking(BuildContext context, Color accent) {
    final labels = CustomizeScreen.reasoningEfforts
        .map(LunaRustBridge.reasoningEffortLabel)
        .toList();
    final selected = CustomizeScreen.reasoningEfforts.indexOf(_reasoningEffort);
    void select(int index) =>
        _selectReasoningEffort(CustomizeScreen.reasoningEfforts[index]);
    if (_compact(context)) {
      return _EffortPicker(
        labels: labels,
        selected: selected,
        onSelect: select,
      );
    }
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    return Column(
      children: [
        const LunaGlassCardDivider(indent: 50),
        Padding(
          padding: const EdgeInsets.fromLTRB(18, 12, 18, 13),
          child: Column(
            spacing: 10,
            children: [
              Row(
                children: [
                  LunaGlyph.thinking(color: ink, size: 18.5),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Text(
                      '思考强度',
                      style: TextStyle(
                        color: ink,
                        fontSize: 15,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                  Text(
                    LunaRustBridge.reasoningEffortLabel(_reasoningEffort),
                    style: TextStyle(
                      color: ink,
                      fontSize: 13,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                ],
              ),
              LunaSlidingLiquidSegment(
                labels: labels,
                selectedIndex: selected,
                accent: accent,
                height: 32,
                fontSize: 11.4,
                onSelected: select,
              ),
            ],
          ),
        ),
      ],
    );
  }

  bool _compact(BuildContext context) =>
      MediaQuery.sizeOf(context).width <
      360 * MediaQuery.textScalerOf(context).scale(1);

  Widget _contextCard(BuildContext context, Color accent) => LunaSurface(
    borderRadius: prism.AppCorner.xl,
    rimIntensity: 0.60,
    frostStrength: 0.40,
    rimAngleRad: -0.68,
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Padding(
          padding: const EdgeInsets.fromLTRB(18.0, 14.0, 18.0, 14.0),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Row(
                children: <Widget>[
                  LunaGlyph.context(
                    color: LunaBackdropStyle.glassForegroundOf(context),
                    size: 19.0,
                  ),
                  const SizedBox(width: 12.0),
                  Text(
                    '上下文长度',
                    style: TextStyle(
                      color: LunaBackdropStyle.glassForegroundOf(context),
                      fontSize: 15.0,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  const SizedBox(width: 12.0),
                  Expanded(
                    child: _numberField(
                      context,
                      key: CustomizeScreen.contextLengthFieldKey,
                      controller: _contextLengthController,
                      hintText: '131072',
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 11.0),
              LunaSlidingLiquidSegment(
                labels: CustomizeScreen.contextPresets
                    .map((e) => e.label)
                    .toList(growable: false),
                selectedIndex: CustomizeScreen.contextPresets.indexWhere(
                  (e) => e.tokens == _contextLength,
                ),
                accent: accent,
                height: 34.0,
                fontSize: 11.5,
                onSelected: (int idx) => _selectContextPreset(
                  CustomizeScreen.contextPresets[idx].tokens,
                ),
              ),
            ],
          ),
        ),

        const LunaGlassCardDivider(indent: 50.0),

        // 上下文阈值 (auto-tracks 80% of 上下文长度; editable)
        Padding(
          padding: const EdgeInsets.fromLTRB(18.0, 13.0, 18.0, 13.0),
          child: Flex(
            direction: _compact(context) ? Axis.vertical : Axis.horizontal,
            crossAxisAlignment: _compact(context)
                ? CrossAxisAlignment.stretch
                : CrossAxisAlignment.center,
            mainAxisSize: MainAxisSize.min,
            children: [
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  LunaGlyph.customize(
                    color: LunaBackdropStyle.glassForegroundOf(context),
                    size: 18.5,
                  ),
                  const SizedBox(width: 12.0),
                  Text(
                    '上下文阈值',
                    style: TextStyle(
                      color: LunaBackdropStyle.glassForegroundOf(context),
                      fontSize: 15.0,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  const SizedBox(width: 8.0),
                  Builder(
                    builder: (context) {
                      final bool isStandard =
                          LunaThemeScope.surfaceStyleOf(context) ==
                          LunaSurfaceStyle.standard;
                      final prism.ColorScheme scheme = prism.Theme.of(context)
                          .colorScheme;
                      final Color chipFill = isStandard
                          ? (_thresholdFollows80Percent
                                ? scheme.primaryContainer
                                : scheme.surfaceContainerHighest)
                          : (_thresholdFollows80Percent
                                ? accent.withAlpha(0x30)
                                : LunaBackdropStyle.glassForegroundOf(context)
                                      .withAlpha(0x14));
                      final Color chipInk = isStandard
                          ? (_thresholdFollows80Percent
                                ? scheme.onPrimaryContainer
                                : scheme.onSurfaceVariant)
                          : (_thresholdFollows80Percent
                                ? LunaBackdropStyle.glassForegroundOf(context)
                                : LunaBackdropStyle.glassForegroundOf(context)
                                      .withAlpha(0x99));
                      return prism.PressSurface(
                        fill: chipFill,
                        shape: prism.AppShape.full,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 8.5,
                          vertical: 3.5,
                        ),
                        onPressed: _resetThresholdTo80Percent,
                        child: Text(
                          '$_thresholdPercent%',
                          style: TextStyle(
                            color: chipInk,
                            fontSize: 11.5,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      );
                    },
                  ),
                ],
              ),
              if (!_compact(context)) const SizedBox(width: 10),
              Flexible(
                flex: _compact(context) ? 0 : 1,
                child: _numberField(
                  context,
                  key: CustomizeScreen.contextThresholdFieldKey,
                  controller: _contextThresholdController,
                ),
              ),
            ],
          ),
        ),
      ],
    ),
  );

  Widget _numberField(
    BuildContext context, {
    required Key key,
    required TextEditingController controller,
    String? hintText,
  }) => TextField(
    contextMenuBuilder: buildLunaTextMenu,
    key: key,
    controller: controller,
    textAlign: TextAlign.end,
    keyboardType: TextInputType.number,
    inputFormatters: <TextInputFormatter>[
      FilteringTextInputFormatter.digitsOnly,
    ],
    style: TextStyle(
      color: LunaBackdropStyle.glassForegroundOf(context),
      fontSize: 14.0,
    ),
    decoration: InputDecoration(
      isDense: true,
      border: InputBorder.none,
      contentPadding: const EdgeInsets.symmetric(vertical: 4.0),
      hintText: hintText,
      hintStyle: hintText == null
          ? null
          : TextStyle(
              color: LunaBackdropStyle.glassForegroundOf(context).withAlpha(0xA8),
              fontSize: 13.5,
            ),
    ),
  );

  String _shortProtocolName(ApiProtocol protocol) {
    switch (protocol) {
      case ApiProtocol.openAiCompatible:
        return 'OpenAI';
      case ApiProtocol.anthropic:
        return 'Anthropic';
      case ApiProtocol.gemini:
        return 'Gemini';
    }
  }

  @override
  Widget build(BuildContext context) {
    final test = LunaRustBridge.connectionTestFor(_cardId).value;

    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (BuildContext context, AppearanceConfigDto appearance, _) {
        final Color accent = LunaThemeScope.of(context).accentColor;
        return PopScope<Object?>(
          canPop: !isModelPickerOpen && !_dirty,
          onPopInvokedWithResult: (bool didPop, Object? _) async {
            if (didPop) return;
            if (isModelPickerOpen) {
              setModelPickerOpen(false);
              return;
            }
            if (_dirty) {
              final discard = await showLunaDestructiveConfirmation(
                context,
                title: '放弃未保存的修改？',
                message: '接口地址或模型配置尚未保存，返回将丢弃这些改动。',
                confirmLabel: '放弃',
              );
              if (discard && context.mounted) {
                setState(() => _dirty = false);
                Navigator.of(context).pop();
              }
            }
          },
          child: LunaSettingsPage(
            adaptiveGlass: true,
            screenKey: CustomizeScreen.textScreenKey,
            controller: _scrollController,
            repaint: _pageTransformRepaint,
            isFastTransition: () => modelPickerMotion.isAnimating,
            bottomPadding: 36.0,
            onBackgroundTap: () {
              FocusManager.instance.primaryFocus?.unfocus();
              if (isModelPickerOpen) setModelPickerOpen(false);
            },
            header: LunaGlassPageHeader(
              title: widget.fromChat ? '连接聊天模型' : '文本模型',
              backButtonKey: CustomizeScreen.textBackButtonKey,
              backRimAngleRad: -0.28,
              onBack: () => Navigator.of(context).maybePop(),
              trailing: lunaSettingsSaveButton(
                key: CustomizeScreen.saveButtonKey,
                semanticsLabel: '保存配置',
                onTap: _save,
              ),
            ),
            buildChildren: (context) => [
              LunaModelKeyIsland(
                scope: LunaModelKeyScope.text,
                cardId: _cardId,
                controller: _apiKeyController,
                fieldKey: CustomizeScreen.apiKeyFieldKey,
                enabled:
                    !_isSaving && !_isFetchingModels && !_isTestingConnection,
                onKeySelected: (slot) =>
                    _draftKey.authorize(slot, _endpointCheck),
              ),
              const SizedBox(height: 14),

              // Card 1: API 协议 / API 地址
              LunaSurface(
                borderRadius: prism.AppCorner.xl,
                rimIntensity: 0.62,
                frostStrength: 0.38,
                rimAngleRad: -0.36,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    // 1) API 协议
                    Padding(
                      padding: const EdgeInsets.fromLTRB(
                        18.0,
                        15.0,
                        18.0,
                        15.0,
                      ),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: <Widget>[
                          Row(
                            children: <Widget>[
                              LunaGlyph.protocol(
                                color: LunaBackdropStyle.glassForegroundOf(
                                  context,
                                ),
                                size: 19.0,
                              ),
                              SizedBox(width: 12.0),
                              Text(
                                'API 协议',
                                style: TextStyle(
                                  color: LunaBackdropStyle.glassForegroundOf(
                                    context,
                                  ),
                                  fontSize: 15.0,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                            ],
                          ),
                          const SizedBox(height: 12.0),
                          LunaSlidingLiquidSegment(
                            labels: ApiProtocol.values
                                .map(_shortProtocolName)
                                .toList(growable: false),
                            selectedIndex: ApiProtocol.values.indexOf(
                              _protocol,
                            ),
                            accent: accent,
                            height: 38.0,
                            fontSize: 13.0,
                            onSelected: (int idx) =>
                                _selectProtocol(ApiProtocol.values[idx]),
                          ),
                        ],
                      ),
                    ),

                    const LunaGlassCardDivider(indent: 50.0),

                    // 2) API 地址
                    Padding(
                      padding: const EdgeInsets.fromLTRB(
                        18.0,
                        13.0,
                        18.0,
                        13.0,
                      ),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: <Widget>[
                          Row(
                            children: <Widget>[
                              LunaGlyph.globeLink(
                                color: LunaBackdropStyle.glassForegroundOf(
                                  context,
                                ),
                                size: 19.0,
                              ),
                              const SizedBox(width: 12.0),
                              Text(
                                'API 地址',
                                style: TextStyle(
                                  color: LunaBackdropStyle.glassForegroundOf(
                                    context,
                                  ),
                                  fontSize: 15.0,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                              const SizedBox(width: 14.0),
                              Expanded(
                                child: TextField(
                                  contextMenuBuilder: buildLunaTextMenu,
                                  key: CustomizeScreen.baseUrlFieldKey,
                                  controller: _baseUrlController,
                                  textAlign: TextAlign.end,
                                  autocorrect: false,
                                  enableSuggestions: false,
                                  keyboardType: TextInputType.url,
                                  style: TextStyle(
                                    color: LunaBackdropStyle.glassForegroundOf(
                                      context,
                                    ),
                                    fontSize: 14.0,
                                  ),
                                  decoration: InputDecoration(
                                    isDense: true,
                                    border: InputBorder.none,
                                    contentPadding: const EdgeInsets.symmetric(
                                      vertical: 4.0,
                                    ),
                                    hintText:
                                        LunaRustBridge.protocolDefaultBaseUrl(
                                          _protocol,
                                        ),
                                    hintStyle: TextStyle(
                                      color:
                                          LunaBackdropStyle.glassForegroundOf(
                                            context,
                                          ).withAlpha(0xA8),
                                      fontSize: 13.5,
                                    ),
                                  ),
                                ),
                              ),
                            ],
                          ),
                          LunaGlassReveal(
                            child: _endpointCheck.isValid
                                ? null
                                : Padding(
                                    padding: const EdgeInsets.only(
                                      left: 31.0,
                                      top: 6.0,
                                    ),
                                    child: Text(
                                      _endpointCheck.errorMessage,
                                      style: TextStyle(
                                        color: lunaSettingsErrorColor(context),
                                        fontSize: 12.0,
                                      ),
                                    ),
                                  ),
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),

              const SizedBox(height: 18.0),

              _buildModelCard(context, accent),

              LunaGlassReveal(
                child: !widget.fromChat || _advanced
                    ? Padding(
                        padding: const EdgeInsets.only(top: 18),
                        child: _contextCard(context, accent),
                      )
                    : null,
              ),

              const SizedBox(height: 18.0),

              LunaModelNetworkActions(
                fetchKey: CustomizeScreen.fetchModelsButtonKey,
                testKey: CustomizeScreen.testConnectionButtonKey,
                fetching: _isFetchingModels,
                testing: _isTestingConnection,
                onFetch: _isSaving || _isFetchingModels || _isTestingConnection
                    ? null
                    : _handleFetchModels,
                onTest: _isSaving || _isFetchingModels || _isTestingConnection
                    ? null
                    : _handleTestConnection,
              ),

              LunaGlassReveal(
                child: test == null
                    ? null
                    : Padding(
                        padding: const EdgeInsets.only(top: 14.0),
                        child: LunaSurface(
                          borderRadius: prism.AppCorner.xl,
                          rimIntensity: 0.54,
                          frostStrength: 0.40,
                          rimAngleRad: 1.15,
                          padding: const EdgeInsets.symmetric(
                            horizontal: 18.0,
                            vertical: 14.0,
                          ),
                          child: Row(
                            crossAxisAlignment: CrossAxisAlignment.center,
                            children: <Widget>[
                              Transform.translate(
                                offset: const Offset(0.0, 0.5),
                                child: Container(
                                  width: 8.0,
                                  height: 8.0,
                                  decoration: BoxDecoration(
                                    shape: BoxShape.circle,
                                    color: test.ok
                                        ? accent
                                        : lunaSettingsErrorColor(context),
                                    border: Border.all(
                                      color:
                                          LunaBackdropStyle.glassForegroundOf(
                                            context,
                                          ).withValues(alpha: .4),
                                    ),
                                  ),
                                ),
                              ),
                              const SizedBox(width: 11.0),
                              Expanded(
                                child: Text(
                                  test.message,
                                  maxLines: 2,
                                  overflow: TextOverflow.ellipsis,
                                  textHeightBehavior: const TextHeightBehavior(
                                    applyHeightToFirstAscent: false,
                                    applyHeightToLastDescent: false,
                                  ),
                                  style: TextStyle(
                                    color: LunaBackdropStyle.glassForegroundOf(
                                      context,
                                    ),
                                    fontSize: 13.5,
                                    fontWeight: FontWeight.w500,
                                    height: 1.2,
                                  ),
                                ),
                              ),
                              if (test.statusCode > 0)
                                Text(
                                  '${test.statusCode}',
                                  textHeightBehavior: const TextHeightBehavior(
                                    applyHeightToFirstAscent: false,
                                    applyHeightToLastDescent: false,
                                  ),
                                  style: TextStyle(
                                    color: LunaBackdropStyle.glassForegroundOf(
                                      context,
                                    ).withAlpha(0x78),
                                    fontSize: 12.0,
                                    fontWeight: FontWeight.w600,
                                    height: 1.2,
                                  ),
                                ),
                            ],
                          ),
                        ),
                      ),
              ),
            ],
          ),
        );
      },
    );
  }
}

class _EffortPicker extends StatefulWidget {
  const _EffortPicker({
    required this.labels,
    required this.selected,
    required this.onSelect,
  });
  final List<String> labels;
  final int selected;
  final ValueChanged<int> onSelect;

  @override
  State<_EffortPicker> createState() => _EffortPickerState();
}

class _EffortPickerState extends State<_EffortPicker>
    with TickerProviderStateMixin, ModelPickerState<_EffortPicker> {
  @override
  Widget build(BuildContext context) => Column(
    children: [
      const LunaGlassCardDivider(indent: 50),
      LunaSettingsRow(
        title: '思考强度',
        icon: (color) => LunaGlyph.thinking(color: color),
        trailingText: widget.labels[widget.selected],
        chevronProgress: modelPickerMotion,
        onTap: toggleModelPicker,
      ),
      LunaModelOptions(
        expanded: isModelPickerOpen,
        motion: modelPickerMotion,
        models: widget.labels,
        primaryModel: widget.labels[widget.selected],
        accent: LunaThemeScope.of(context).accentColor,
        onSelect: (id) {
          setModelPickerOpen(false);
          widget.onSelect(widget.labels.indexOf(id));
        },
      ),
    ],
  );
}
