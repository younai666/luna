import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/services.dart';

import 'package:luna/widgets/luna_text_menu.dart';
import 'package:luna/screens/image_model_screen.dart';
import 'package:luna/services/luna_model_keys.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_model_key_island.dart';
import 'package:luna/widgets/luna_page_route.dart';

enum _ModelDropletMode { closed, pickPrimary, catalog }

/// Minimalist fullscreen OLED Liquid Glass `自定义` Hub hosting two independent
/// Liquid Glass capsule islands:
/// 1. `文本模型` -> pushes [TextModelConfigScreen] (exact untouched layout)
/// 2. `生图模型` -> pushes [ImageModelConfigScreen] (image protocols, quality,
///    silent img2img & animated GIF support)
class CustomizeScreen extends StatefulWidget {
  const CustomizeScreen({super.key});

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
  static const Key modelCatalogRowKey = Key('luna_customize_model_catalog');
  static const Key dropletCapsuleKey = Key('luna_customize_droplet_capsule');
  static const Key dropletEmptyFetchKey = Key('luna_customize_droplet_fetch');
  static const Key contextLengthFieldKey = Key('luna_customize_context_length');
  static const Key contextThresholdFieldKey = Key(
    'luna_customize_context_threshold',
  );

  static const List<({String label, int tokens})> contextPresets =
      <({String label, int tokens})>[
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

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safe = MediaQuery.paddingOf(context);
    final double headerClearance = safe.top + 82.0;

    return ValueListenableBuilder<ProviderConfigDto>(
      valueListenable: LunaRustBridge.providerConfig,
      builder: (BuildContext context, ProviderConfigDto textCfg, _) {
        return ValueListenableBuilder<ImageProviderConfigDto>(
          valueListenable: LunaRustBridge.imageProviderConfig,
          builder: (BuildContext context, ImageProviderConfigDto imageCfg, _) {
            return Scaffold(
              key: CustomizeScreen.screenKey,
              backgroundColor: LunaColors.pureBlack,
              body: LunaPageBackdrop(
                isChat: false,
                child: Stack(
                  children: <Widget>[
                    Positioned.fill(
                      child: LiquidGlassTransformScope(
                        repaint: _scrollController,
                        child: ListView(
                          controller: _scrollController,
                          physics: const BouncingScrollPhysics(
                            parent: AlwaysScrollableScrollPhysics(),
                          ),
                          padding: EdgeInsets.fromLTRB(
                            16.0,
                            headerClearance,
                            16.0,
                            safe.bottom + 32.0,
                          ),
                          children: <Widget>[
                            // Island 1: `文本模型`
                            LiquidGlassCard(
                              borderRadius: 26.0,
                              rimIntensity: 0.62,
                              frostStrength: 0.38,
                              rimAngleRad: -0.36,
                              rimSpread: -0.04,
                              interactive: true,
                              onTap: () => _push(const TextModelConfigScreen()),
                              child: Padding(
                                key: CustomizeScreen.textModelEntryKey,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 18.0,
                                  vertical: 18.0,
                                ),
                                child: Row(
                                  children: <Widget>[
                                    const LunaCustomizeGlyph(
                                      size: 20.0,
                                      color: LunaColors.pureWhite,
                                    ),
                                    const SizedBox(width: 14.0),
                                    const Text(
                                      '文本模型',
                                      style: TextStyle(
                                        color: LunaColors.pureWhite,
                                        fontSize: 16.0,
                                        fontWeight: FontWeight.w500,
                                      ),
                                    ),
                                    const SizedBox(width: 12.0),
                                    Expanded(
                                      child: Text(
                                        textCfg.primaryModel.isEmpty
                                            ? '未配置'
                                            : textCfg.primaryModel,
                                        textAlign: TextAlign.right,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: const TextStyle(
                                          color: Color(0x78FFFFFF),
                                          fontSize: 13.5,
                                        ),
                                      ),
                                    ),
                                    const SizedBox(width: 8.0),
                                    const LunaChevronRightGlyph(
                                      size: 14.5,
                                      color: Color(0x66FFFFFF),
                                    ),
                                  ],
                                ),
                              ),
                            ),

                            const SizedBox(height: 16.0),

                            // Island 2: `生图模型`
                            LiquidGlassCard(
                              borderRadius: 26.0,
                              rimIntensity: 0.62,
                              frostStrength: 0.38,
                              rimAngleRad: 0.32,
                              rimSpread: 0.04,
                              interactive: true,
                              onTap: () =>
                                  _push(const ImageModelConfigScreen()),
                              child: Padding(
                                key: CustomizeScreen.imageModelEntryKey,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 18.0,
                                  vertical: 18.0,
                                ),
                                child: Row(
                                  children: <Widget>[
                                    const LunaPhotoGlyph(
                                      size: 20.0,
                                      color: LunaColors.pureWhite,
                                    ),
                                    const SizedBox(width: 14.0),
                                    const Text(
                                      '生图模型',
                                      style: TextStyle(
                                        color: LunaColors.pureWhite,
                                        fontSize: 16.0,
                                        fontWeight: FontWeight.w500,
                                      ),
                                    ),
                                    const SizedBox(width: 12.0),
                                    Expanded(
                                      child: Text(
                                        imageCfg.primaryModel.isEmpty
                                            ? '未配置'
                                            : imageCfg.primaryModel,
                                        textAlign: TextAlign.right,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: const TextStyle(
                                          color: Color(0x78FFFFFF),
                                          fontSize: 13.5,
                                        ),
                                      ),
                                    ),
                                    const SizedBox(width: 8.0),
                                    const LunaChevronRightGlyph(
                                      size: 14.5,
                                      color: Color(0x66FFFFFF),
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),

                    Positioned(
                      left: 0.0,
                      right: 0.0,
                      top: 0.0,
                      child: LunaGlassPageHeader(
                        title: '自定义',
                        backButtonKey: CustomizeScreen.backButtonKey,
                        backRimAngleRad: -0.28,
                        onBack: () => Navigator.of(context).maybePop(),
                      ),
                    ),
                  ],
                ),
              ),
            );
          },
        );
      },
    );
  }
}

/// Fullscreen OLED Liquid Glass `文本模型` page (exact original layout preserved).
class TextModelConfigScreen extends StatefulWidget {
  const TextModelConfigScreen({super.key});

  @override
  State<TextModelConfigScreen> createState() => _CustomizeScreenState();
}

class _CustomizeScreenState extends State<TextModelConfigScreen>
    with TickerProviderStateMixin {
  static const SpringDescription _dropletOpenSpring = SpringDescription(
    mass: 1.0,
    stiffness: 300.0,
    damping: 21.5,
  );
  static const SpringDescription _dropletCloseSpring = SpringDescription(
    mass: 1.0,
    stiffness: 410.0,
    damping: 33.0,
  );
  static const Tolerance _springTol = Tolerance(
    distance: 0.004,
    velocity: 0.02,
  );

  final ScrollController _scrollController = ScrollController();
  late final TextEditingController _baseUrlController;
  late final TextEditingController _apiKeyController;
  late final TextEditingController _contextLengthController;
  late final TextEditingController _contextThresholdController;
  late final AnimationController _spinController;
  late final AnimationController _dropletController;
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

  _ModelDropletMode _dropletMode = _ModelDropletMode.closed;
  _ModelDropletMode _renderedDropletMode = _ModelDropletMode.pickPrimary;
  int _dropletAnimGen = 0;

  late EndpointValidationDto _endpointCheck;

  bool get _isDropletOpen => _dropletMode != _ModelDropletMode.closed;

  @override
  void initState() {
    super.initState();
    final ProviderConfigDto initial = LunaRustBridge.providerConfig.value;
    _protocol = initial.protocol;
    _primaryModel = initial.primaryModel;
    _models = List<ModelCatalogEntry>.from(initial.models);
    _contextLength = initial.contextLength;
    _contextThreshold = initial.contextThreshold;
    _reasoningEffort = initial.reasoningEffort;
    final int expected80 = (_contextLength * 80) ~/ 100;
    _thresholdFollows80Percent = (_contextThreshold - expected80).abs() <= 4;
    LunaRustBridge.lastConnectionTest.addListener(_connectionTestChanged);

    _baseUrlController = TextEditingController(text: initial.baseUrl)
      ..addListener(_handleBaseUrlChanged);
    _apiKeyController = TextEditingController();
    _contextLengthController = TextEditingController(
      text: _contextLength.toString(),
    )..addListener(_handleContextLengthTyped);
    _contextThresholdController = TextEditingController(
      text: _contextThreshold.toString(),
    )..addListener(_handleContextThresholdTyped);

    _endpointCheck = LunaRustBridge.validateEndpoint(
      protocol: _protocol,
      rawBaseUrl: _baseUrlController.text,
    );

    _spinController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 900),
    );
    _dropletController = AnimationController.unbounded(vsync: this, value: 0.0);
    _pageTransformRepaint = Listenable.merge(<Listenable>[
      _scrollController,
      _dropletController,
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
    LunaRustBridge.lastConnectionTest.removeListener(_connectionTestChanged);
    _contextLengthController
      ..removeListener(_handleContextLengthTyped)
      ..dispose();
    _contextThresholdController
      ..removeListener(_handleContextThresholdTyped)
      ..dispose();
    _spinController.dispose();
    _dropletController.dispose();
    super.dispose();
  }

  void _haptic() => HapticFeedback.selectionClick();

  void _connectionTestChanged() => setState(() {});

  void _handleBaseUrlChanged() {
    final EndpointValidationDto next = LunaRustBridge.validateEndpoint(
      protocol: _protocol,
      rawBaseUrl: _baseUrlController.text,
    );
    setState(() {
      _endpointCheck = next;
      _dirty = true;
    });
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

  void _toggleDroplet(_ModelDropletMode target) {
    _haptic();
    FocusManager.instance.primaryFocus?.unfocus();
    if (_dropletMode == target) {
      _closeDroplet();
      return;
    }
    final bool wasOpen = _isDropletOpen;
    setState(() {
      _dropletMode = target;
      _renderedDropletMode = target;
    });
    final int gen = ++_dropletAnimGen;
    final double start = _dropletController.value.clamp(0.0, 1.08);
    final double launchVel = wasOpen ? 1.8 : 2.6;
    _dropletController
        .animateWith(
          SpringSimulation(
            _dropletOpenSpring,
            wasOpen ? math.min(start, 0.72) : start,
            1.0,
            launchVel,
            tolerance: _springTol,
          ),
        )
        .whenComplete(() {
          if (mounted &&
              gen == _dropletAnimGen &&
              _isDropletOpen &&
              !_dropletController.isAnimating) {
            _dropletController.value = 1.0;
          }
        });
  }

  void _closeDroplet() {
    if (!_isDropletOpen && _dropletController.value <= 0.001) return;
    setState(() => _dropletMode = _ModelDropletMode.closed);
    final int gen = ++_dropletAnimGen;
    final double start = _dropletController.value.clamp(0.0, 1.08);
    _dropletController
        .animateWith(
          SpringSimulation(
            _dropletCloseSpring,
            start,
            0.0,
            -2.4,
            tolerance: _springTol,
          ),
        )
        .whenComplete(() {
          if (mounted &&
              gen == _dropletAnimGen &&
              !_isDropletOpen &&
              !_dropletController.isAnimating) {
            _dropletController.value = 0.0;
          }
        });
  }

  void _selectProtocol(ApiProtocol nextProtocol) {
    if (_protocol == nextProtocol) return;
    _haptic();
    final String currentUrl = _baseUrlController.text.trim();
    final String prevDefault = LunaRustBridge.protocolDefaultBaseUrl(_protocol);
    final String nextDefault = LunaRustBridge.protocolDefaultBaseUrl(
      nextProtocol,
    );

    setState(() {
      _protocol = nextProtocol;
      _dirty = true;
      if (currentUrl.isEmpty || currentUrl == prevDefault) {
        _baseUrlController.text = nextDefault;
      }
      _endpointCheck = LunaRustBridge.validateEndpoint(
        protocol: _protocol,
        rawBaseUrl: _baseUrlController.text,
      );
    });
  }

  bool get _matchesSavedEndpoint {
    final saved = LunaRustBridge.providerConfig.value;
    return _endpointCheck.isValid &&
        saved.protocol == _protocol &&
        saved.baseUrl == _endpointCheck.normalizedBaseUrl;
  }

  Future<bool> _persistCurrentConfig({bool showToast = true}) async {
    if (_isSaving) return false;
    final EndpointValidationDto check = LunaRustBridge.validateEndpoint(
      protocol: _protocol,
      rawBaseUrl: _baseUrlController.text,
    );
    if (!check.isValid) {
      setState(() => _endpointCheck = check);
      showLunaToast(context, check.errorMessage, isError: true);
      return false;
    }

    setState(() => _isSaving = true);
    try {
      final String enteredKey = _apiKeyController.text.trim();
      final ProviderConfigDto saved = await LunaRustBridge.saveCustomizeConfig(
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

  Future<void> _handleFetchModels() async {
    if (_isFetchingModels || _isSaving) return;
    _haptic();
    FocusManager.instance.primaryFocus?.unfocus();

    final EndpointValidationDto check = LunaRustBridge.validateEndpoint(
      protocol: _protocol,
      rawBaseUrl: _baseUrlController.text,
    );
    if (!check.isValid) {
      setState(() => _endpointCheck = check);
      showLunaToast(context, check.errorMessage, isError: true);
      return;
    }

    final protocol = _protocol;
    final baseUrl = check.normalizedBaseUrl;
    final bool savedEndpoint = _matchesSavedEndpoint;
    final String? overrideKey = savedEndpoint
        ? null
        : _apiKeyController.text.trim();
    if (savedEndpoint && (_apiKeyController.text.trim().isNotEmpty || _dirty)) {
      if (!await _persistCurrentConfig(showToast: false) || !mounted) return;
    }

    setState(() => _isFetchingModels = true);
    _spinController.repeat();
    try {
      final FetchModelsResultDto result = await LunaRustBridge.fetchModels(
        protocol: protocol,
        baseUrl: baseUrl,
        apiKeyOverride: overrideKey,
      );
      if (!mounted ||
          _protocol != protocol ||
          _endpointCheck.normalizedBaseUrl != baseUrl) {
        return;
      }
      if (result.ok) {
        final remoteIds = result.models.map((model) => model.id).toSet();
        setState(() {
          _models = [
            ..._models.where(
              (model) => model.isManual && !remoteIds.contains(model.id),
            ),
            ...result.models,
          ];
          if (_primaryModel.isEmpty && result.primaryModel.isNotEmpty) {
            _primaryModel = result.primaryModel;
          }
          _dirty |= !savedEndpoint;
        });
        showLunaToast(context, result.message);
        // Smoothly glide open the fluid model capsule right after fetch succeeds
        // so the user can pick their primary model immediately.
        if (!_isDropletOpen && _models.isNotEmpty) {
          _toggleDroplet(_ModelDropletMode.pickPrimary);
        }
      } else {
        showLunaToast(context, result.message, isError: true);
      }
    } finally {
      if (mounted) {
        _spinController
          ..stop()
          ..value = 0.0;
        setState(() => _isFetchingModels = false);
      }
    }
  }

  Future<void> _handleTestConnection() async {
    if (_isTestingConnection || _isSaving) return;
    _haptic();
    FocusManager.instance.primaryFocus?.unfocus();

    final EndpointValidationDto check = LunaRustBridge.validateEndpoint(
      protocol: _protocol,
      rawBaseUrl: _baseUrlController.text,
    );
    if (!check.isValid) {
      setState(() => _endpointCheck = check);
      showLunaToast(context, check.errorMessage, isError: true);
      return;
    }

    final protocol = _protocol;
    final baseUrl = check.normalizedBaseUrl;
    final bool savedEndpoint = _matchesSavedEndpoint;
    final String? overrideKey = savedEndpoint
        ? null
        : _apiKeyController.text.trim();
    if (savedEndpoint && (_apiKeyController.text.trim().isNotEmpty || _dirty)) {
      if (!await _persistCurrentConfig(showToast: false) || !mounted) return;
    }

    setState(() => _isTestingConnection = true);
    try {
      await LunaRustBridge.testConnection(
        protocol: protocol,
        baseUrl: baseUrl,
        primaryModel: _primaryModel,
        apiKeyOverride: overrideKey,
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
    setState(() {
      _primaryModel = modelId;
      _dirty = true;
    });
    _closeDroplet();
    if (_matchesSavedEndpoint) await _persistCurrentConfig(showToast: false);
    if (mounted) {
      showLunaToast(context, '主模型：$modelId');
    }
  }

  Future<void> _deleteCatalogModel(String modelId) async {
    _haptic();
    final ProviderConfigDto next = await LunaRustBridge.deleteCatalogModel(
      modelId,
    );
    if (!mounted) return;
    setState(() {
      _models = List<ModelCatalogEntry>.from(next.models);
      _primaryModel = next.primaryModel;
    });
  }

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
    final EdgeInsets safe = MediaQuery.paddingOf(context);
    final double headerClearance = safe.top + 82.0;
    final test = LunaRustBridge.lastConnectionTest.value;

    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (BuildContext context, AppearanceConfigDto appearance, _) {
        final Color accent = Color(appearance.accentColor);
        return PopScope<Object?>(
          canPop: !_isDropletOpen,
          onPopInvokedWithResult: (bool didPop, Object? _) {
            if (!didPop && _isDropletOpen) {
              _closeDroplet();
            }
          },
          child: Scaffold(
            key: CustomizeScreen.textScreenKey,
            backgroundColor: LunaColors.pureBlack,
            body: LunaPageBackdrop(
              isChat: false,
              child: Stack(
                children: <Widget>[
                  Positioned.fill(
                    child: LiquidGlassTransformScope(
                      repaint: _pageTransformRepaint,
                      child: GestureDetector(
                        behavior: HitTestBehavior.translucent,
                        onTap: () {
                          FocusManager.instance.primaryFocus?.unfocus();
                          if (_isDropletOpen) {
                            _closeDroplet();
                          }
                        },
                        child: ListView(
                          controller: _scrollController,
                          physics: const BouncingScrollPhysics(
                            parent: AlwaysScrollableScrollPhysics(),
                          ),
                          padding: EdgeInsets.fromLTRB(
                            16.0,
                            headerClearance,
                            16.0,
                            safe.bottom + 36.0,
                          ),
                          children: <Widget>[
                            LunaModelKeyIsland(
                              scope: LunaModelKeyScope.text,
                              controller: _apiKeyController,
                              fieldKey: CustomizeScreen.apiKeyFieldKey,
                              enabled:
                                  !_isSaving &&
                                  !_isFetchingModels &&
                                  !_isTestingConnection,
                            ),
                            const SizedBox(height: 14),

                            // Card 1: API 协议 / API 地址
                            LiquidGlassCard(
                              borderRadius: 26.0,
                              rimIntensity: 0.62,
                              frostStrength: 0.38,
                              rimAngleRad: -0.36,
                              rimSpread: -0.05,
                              child: Column(
                                children: <Widget>[
                                  // 1) API 协议
                                  Padding(
                                    padding: const EdgeInsets.fromLTRB(
                                      18.0,
                                      15.0,
                                      16.0,
                                      15.0,
                                    ),
                                    child: Column(
                                      crossAxisAlignment:
                                          CrossAxisAlignment.start,
                                      children: <Widget>[
                                        const Row(
                                          children: <Widget>[
                                            LunaProtocolGlyph(size: 19.0),
                                            SizedBox(width: 12.0),
                                            Text(
                                              'API 协议',
                                              style: TextStyle(
                                                color: LunaColors.pureWhite,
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
                                          selectedIndex: ApiProtocol.values
                                              .indexOf(_protocol),
                                          accent: accent,
                                          height: 38.0,
                                          fontSize: 13.0,
                                          onSelected: (int idx) =>
                                              _selectProtocol(
                                                ApiProtocol.values[idx],
                                              ),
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
                                      16.0,
                                      13.0,
                                    ),
                                    child: Column(
                                      crossAxisAlignment:
                                          CrossAxisAlignment.start,
                                      children: <Widget>[
                                        Row(
                                          children: <Widget>[
                                            const LunaGlobeLinkGlyph(
                                              size: 19.0,
                                            ),
                                            const SizedBox(width: 12.0),
                                            const Text(
                                              'API 地址',
                                              style: TextStyle(
                                                color: LunaColors.pureWhite,
                                                fontSize: 15.0,
                                                fontWeight: FontWeight.w600,
                                              ),
                                            ),
                                            const SizedBox(width: 14.0),
                                            Expanded(
                                              child: TextField(
                                                contextMenuBuilder:
                                                    buildLunaTextMenu,
                                                key: CustomizeScreen
                                                    .baseUrlFieldKey,
                                                controller: _baseUrlController,
                                                textAlign: TextAlign.end,
                                                autocorrect: false,
                                                enableSuggestions: false,
                                                keyboardType: TextInputType.url,
                                                style: const TextStyle(
                                                  color: LunaColors.primaryText,
                                                  fontSize: 14.0,
                                                ),
                                                decoration: InputDecoration(
                                                  isDense: true,
                                                  border: InputBorder.none,
                                                  contentPadding:
                                                      const EdgeInsets.symmetric(
                                                        vertical: 4.0,
                                                      ),
                                                  hintText:
                                                      LunaRustBridge.protocolDefaultBaseUrl(
                                                        _protocol,
                                                      ),
                                                  hintStyle: const TextStyle(
                                                    color: Color(0x4AFFFFFF),
                                                    fontSize: 13.5,
                                                  ),
                                                ),
                                              ),
                                            ),
                                          ],
                                        ),
                                        AnimatedSize(
                                          duration: const Duration(
                                            milliseconds: 240,
                                          ),
                                          curve: const Cubic(
                                            0.20,
                                            0.96,
                                            0.30,
                                            1.0,
                                          ),
                                          alignment: Alignment.topLeft,
                                          child: _endpointCheck.isValid
                                              ? const SizedBox.shrink()
                                              : Padding(
                                                  padding:
                                                      const EdgeInsets.only(
                                                        left: 31.0,
                                                        top: 6.0,
                                                      ),
                                                  child: Text(
                                                    _endpointCheck.errorMessage,
                                                    style: const TextStyle(
                                                      color: Color(0xFFC96873),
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

                            // Card 2 + Unified sminCubic fluid droplet capsule for
                            // `选择主模型`, `模型目录`, and global `思考强度`.
                            _LiquidModelDropletCard(
                              dropletAnimation: _dropletController,
                              activeMode: _dropletMode,
                              renderedMode: _renderedDropletMode,
                              primaryModel: _primaryModel,
                              models: _models,
                              reasoningEffort: _reasoningEffort,
                              accent: accent,
                              isFetching: _isFetchingModels,
                              onPrimaryRowTap: () =>
                                  _toggleDroplet(_ModelDropletMode.pickPrimary),
                              onCatalogRowTap: () =>
                                  _toggleDroplet(_ModelDropletMode.catalog),
                              onSelectModel: _selectPrimaryModel,
                              onDeleteModel: _deleteCatalogModel,
                              onSelectReasoningEffort: _selectReasoningEffort,
                              onRequestFetchModels: () {
                                _closeDroplet();
                                _handleFetchModels();
                              },
                            ),

                            const SizedBox(height: 18.0),

                            // Card 3: 上下文长度 (presets 128K/256K/512K/1M/2M + custom) & 上下文阈值 (auto 80%)
                            LiquidGlassCard(
                              borderRadius: 26.0,
                              rimIntensity: 0.60,
                              frostStrength: 0.40,
                              rimAngleRad: -0.68,
                              child: Column(
                                children: <Widget>[
                                  Padding(
                                    padding: const EdgeInsets.fromLTRB(
                                      18.0,
                                      14.0,
                                      16.0,
                                      14.0,
                                    ),
                                    child: Column(
                                      crossAxisAlignment:
                                          CrossAxisAlignment.start,
                                      children: <Widget>[
                                        Row(
                                          children: <Widget>[
                                            const LunaContextGlyph(size: 19.0),
                                            const SizedBox(width: 12.0),
                                            const Text(
                                              '上下文长度',
                                              style: TextStyle(
                                                color: LunaColors.pureWhite,
                                                fontSize: 15.0,
                                                fontWeight: FontWeight.w600,
                                              ),
                                            ),
                                            const SizedBox(width: 12.0),
                                            Expanded(
                                              child: TextField(
                                                contextMenuBuilder:
                                                    buildLunaTextMenu,
                                                key: CustomizeScreen
                                                    .contextLengthFieldKey,
                                                controller:
                                                    _contextLengthController,
                                                textAlign: TextAlign.end,
                                                keyboardType:
                                                    TextInputType.number,
                                                inputFormatters:
                                                    <TextInputFormatter>[
                                                      FilteringTextInputFormatter
                                                          .digitsOnly,
                                                    ],
                                                style: const TextStyle(
                                                  color: LunaColors.primaryText,
                                                  fontSize: 14.0,
                                                ),
                                                decoration:
                                                    const InputDecoration(
                                                      isDense: true,
                                                      border: InputBorder.none,
                                                      contentPadding:
                                                          EdgeInsets.symmetric(
                                                            vertical: 4.0,
                                                          ),
                                                      hintText: '262144',
                                                      hintStyle: TextStyle(
                                                        color: Color(
                                                          0x4AFFFFFF,
                                                        ),
                                                        fontSize: 13.5,
                                                      ),
                                                    ),
                                              ),
                                            ),
                                          ],
                                        ),
                                        const SizedBox(height: 11.0),
                                        LunaSlidingLiquidSegment(
                                          labels: CustomizeScreen.contextPresets
                                              .map((e) => e.label)
                                              .toList(growable: false),
                                          selectedIndex: CustomizeScreen
                                              .contextPresets
                                              .indexWhere(
                                                (e) =>
                                                    e.tokens == _contextLength,
                                              ),
                                          accent: accent,
                                          height: 34.0,
                                          fontSize: 12.2,
                                          onSelected: (int idx) =>
                                              _selectContextPreset(
                                                CustomizeScreen
                                                    .contextPresets[idx]
                                                    .tokens,
                                              ),
                                        ),
                                      ],
                                    ),
                                  ),

                                  const LunaGlassCardDivider(indent: 50.0),

                                  // 上下文阈值 (auto-tracks 80% of 上下文长度; editable)
                                  Padding(
                                    padding: const EdgeInsets.fromLTRB(
                                      18.0,
                                      13.0,
                                      16.0,
                                      13.0,
                                    ),
                                    child: Row(
                                      children: <Widget>[
                                        const LunaCustomizeGlyph(size: 18.5),
                                        const SizedBox(width: 12.0),
                                        const Text(
                                          '上下文阈值',
                                          style: TextStyle(
                                            color: LunaColors.pureWhite,
                                            fontSize: 15.0,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                        const SizedBox(width: 8.0),
                                        GestureDetector(
                                          behavior: HitTestBehavior.opaque,
                                          onTap: _resetThresholdTo80Percent,
                                          child: Container(
                                            padding: const EdgeInsets.symmetric(
                                              horizontal: 7.5,
                                              vertical: 2.5,
                                            ),
                                            decoration: BoxDecoration(
                                              color: _thresholdFollows80Percent
                                                  ? accent.withAlpha(0x30)
                                                  : const Color(0x14FFFFFF),
                                              borderRadius:
                                                  BorderRadius.circular(10.0),
                                            ),
                                            child: Text(
                                              '$_thresholdPercent%',
                                              style: TextStyle(
                                                color:
                                                    _thresholdFollows80Percent
                                                    ? LunaColors.pureWhite
                                                    : const Color(0x99FFFFFF),
                                                fontSize: 11.5,
                                                fontWeight: FontWeight.w600,
                                              ),
                                            ),
                                          ),
                                        ),
                                        const SizedBox(width: 10.0),
                                        Expanded(
                                          child: TextField(
                                            contextMenuBuilder:
                                                buildLunaTextMenu,
                                            key: CustomizeScreen
                                                .contextThresholdFieldKey,
                                            controller:
                                                _contextThresholdController,
                                            textAlign: TextAlign.end,
                                            keyboardType: TextInputType.number,
                                            inputFormatters:
                                                <TextInputFormatter>[
                                                  FilteringTextInputFormatter
                                                      .digitsOnly,
                                                ],
                                            style: const TextStyle(
                                              color: LunaColors.primaryText,
                                              fontSize: 14.0,
                                            ),
                                            decoration: const InputDecoration(
                                              isDense: true,
                                              border: InputBorder.none,
                                              contentPadding:
                                                  EdgeInsets.symmetric(
                                                    vertical: 4.0,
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

                            // Row 4: Independent Liquid Glass action capsules (获取模型 / 测试连接)
                            Row(
                              children: <Widget>[
                                Expanded(
                                  child: LiquidGlassCard(
                                    key: CustomizeScreen.fetchModelsButtonKey,
                                    borderRadius: 24.0,
                                    rimIntensity: 0.64,
                                    frostStrength: 0.36,
                                    rimAngleRad: -0.92,
                                    rimSpread: -0.10,
                                    interactive: true,
                                    onTap: _isFetchingModels
                                        ? null
                                        : _handleFetchModels,
                                    semanticsLabel: '获取模型',
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 14.0,
                                      vertical: 15.0,
                                    ),
                                    child: Row(
                                      mainAxisAlignment:
                                          MainAxisAlignment.center,
                                      children: <Widget>[
                                        RotationTransition(
                                          turns: _spinController,
                                          child: const LunaRefreshGlyph(
                                            size: 18.0,
                                          ),
                                        ),
                                        const SizedBox(width: 8.0),
                                        Text(
                                          _isFetchingModels ? '获取中' : '获取模型',
                                          style: const TextStyle(
                                            color: LunaColors.pureWhite,
                                            fontSize: 14.5,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                ),
                                const SizedBox(width: 12.0),
                                Expanded(
                                  child: LiquidGlassCard(
                                    key:
                                        CustomizeScreen.testConnectionButtonKey,
                                    borderRadius: 24.0,
                                    rimIntensity: 0.68,
                                    frostStrength: 0.34,
                                    rimAngleRad: 0.38,
                                    rimSpread: -0.12,
                                    interactive: true,
                                    onTap: _isTestingConnection
                                        ? null
                                        : _handleTestConnection,
                                    semanticsLabel: '测试连接',
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 14.0,
                                      vertical: 15.0,
                                    ),
                                    child: Row(
                                      mainAxisAlignment:
                                          MainAxisAlignment.center,
                                      children: <Widget>[
                                        LunaPulseBoltGlyph(
                                          size: 18.0,
                                          color: _isTestingConnection
                                              ? const Color(0xBBFFFFFF)
                                              : LunaColors.pureWhite,
                                        ),
                                        const SizedBox(width: 8.0),
                                        Text(
                                          _isTestingConnection ? '测试中' : '测试连接',
                                          style: const TextStyle(
                                            color: LunaColors.pureWhite,
                                            fontSize: 14.5,
                                            fontWeight: FontWeight.w700,
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                ),
                              ],
                            ),

                            // Smooth animated connection test status capsule (no duplicate snackbar).
                            AnimatedSize(
                              duration: const Duration(milliseconds: 340),
                              curve: const Cubic(0.20, 0.96, 0.30, 1.0),
                              alignment: Alignment.topCenter,
                              child: AnimatedSwitcher(
                                duration: const Duration(milliseconds: 260),
                                switchInCurve: const Cubic(
                                  0.20,
                                  0.96,
                                  0.30,
                                  1.0,
                                ),
                                switchOutCurve: Curves.easeInCubic,
                                transitionBuilder:
                                    (Widget child, Animation<double> anim) {
                                      return FadeTransition(
                                        opacity: anim,
                                        child: SlideTransition(
                                          position: Tween<Offset>(
                                            begin: const Offset(0.0, -0.16),
                                            end: Offset.zero,
                                          ).animate(anim),
                                          child: child,
                                        ),
                                      );
                                    },
                                child: test == null
                                    ? const SizedBox.shrink()
                                    : Padding(
                                        key: ValueKey<String>(
                                          '${test.ok}_${test.statusCode}_${test.message}',
                                        ),
                                        padding: const EdgeInsets.only(
                                          top: 14.0,
                                        ),
                                        child: LiquidGlassCard(
                                          borderRadius: 22.0,
                                          rimIntensity: 0.54,
                                          frostStrength: 0.40,
                                          rimAngleRad: 1.15,
                                          padding: const EdgeInsets.symmetric(
                                            horizontal: 18.0,
                                            vertical: 14.0,
                                          ),
                                          child: Row(
                                            crossAxisAlignment:
                                                CrossAxisAlignment.center,
                                            children: <Widget>[
                                              Transform.translate(
                                                offset: const Offset(0.0, 0.5),
                                                child: Container(
                                                  width: 8.0,
                                                  height: 8.0,
                                                  decoration: BoxDecoration(
                                                    shape: BoxShape.circle,
                                                    color: test.ok
                                                        ? const Color(
                                                            0xFF4ADE80,
                                                          )
                                                        : const Color(
                                                            0xFFFF6B98,
                                                          ),
                                                  ),
                                                ),
                                              ),
                                              const SizedBox(width: 11.0),
                                              Expanded(
                                                child: Text(
                                                  test.message,
                                                  maxLines: 2,
                                                  overflow:
                                                      TextOverflow.ellipsis,
                                                  textHeightBehavior:
                                                      const TextHeightBehavior(
                                                        applyHeightToFirstAscent:
                                                            false,
                                                        applyHeightToLastDescent:
                                                            false,
                                                      ),
                                                  style: const TextStyle(
                                                    color:
                                                        LunaColors.primaryText,
                                                    fontSize: 13.5,
                                                    fontWeight: FontWeight.w500,
                                                    height: 1.2,
                                                  ),
                                                ),
                                              ),
                                              if (test.statusCode > 0)
                                                Text(
                                                  '${test.statusCode}',
                                                  textHeightBehavior:
                                                      const TextHeightBehavior(
                                                        applyHeightToFirstAscent:
                                                            false,
                                                        applyHeightToLastDescent:
                                                            false,
                                                      ),
                                                  style: const TextStyle(
                                                    color: Color(0x78FFFFFF),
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
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),

                  // Floating minimalist header
                  Positioned(
                    left: 0.0,
                    right: 0.0,
                    top: 0.0,
                    child: LunaGlassPageHeader(
                      title: '文本模型',
                      backButtonKey: CustomizeScreen.textBackButtonKey,
                      backRimAngleRad: -0.28,
                      onBack: () => Navigator.of(context).maybePop(),
                      trailing: LiquidGlassCircleButton(
                        key: CustomizeScreen.saveButtonKey,
                        size: 46.0,
                        rimIntensity: 0.68,
                        rimAngleRad: 0.52,
                        rimSpread: 0.06,
                        motion: LiquidButtonMotion.composeJelly,
                        semanticsLabel: '保存配置',
                        onTap: () => _persistCurrentConfig(),
                        child: const LunaCheckGlyph(
                          size: 20.0,
                          color: LunaColors.pureWhite,
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

/// Unified single-pass `LiquidGlassBackdrop` card hosting `选择主模型` & `模型目录`
/// plus a spring-driven `sminCubic` liquid-droplet capsule that flows fluidly
/// out of the card just like `+ -> 照片` in the main typing bar.
class _LiquidModelDropletCard extends StatefulWidget {
  const _LiquidModelDropletCard({
    required this.dropletAnimation,
    required this.activeMode,
    required this.renderedMode,
    required this.primaryModel,
    required this.models,
    required this.reasoningEffort,
    required this.accent,
    required this.isFetching,
    required this.onPrimaryRowTap,
    required this.onCatalogRowTap,
    required this.onSelectModel,
    required this.onDeleteModel,
    required this.onSelectReasoningEffort,
    required this.onRequestFetchModels,
  });

  final AnimationController dropletAnimation;
  final _ModelDropletMode activeMode;
  final _ModelDropletMode renderedMode;
  final String primaryModel;
  final List<ModelCatalogEntry> models;
  final ReasoningEffort reasoningEffort;
  final Color accent;
  final bool isFetching;
  final VoidCallback onPrimaryRowTap;
  final VoidCallback onCatalogRowTap;
  final ValueChanged<String> onSelectModel;
  final ValueChanged<String> onDeleteModel;
  final ValueChanged<ReasoningEffort> onSelectReasoningEffort;
  final VoidCallback onRequestFetchModels;

  @override
  State<_LiquidModelDropletCard> createState() =>
      _LiquidModelDropletCardState();
}

class _LiquidModelDropletCardState extends State<_LiquidModelDropletCard> {
  static const double _mainCardHeight = 204.0;
  static const double _dropletGap = 10.0;
  static const double _emptyCapsuleHeight = 46.0;
  static const double _emptyCapsuleWidth = 176.0;
  static const double _modelRowHeight = 46.0;
  static const double _maxListDropletHeight = 236.0;

  ui.FragmentProgram? _program;
  ui.FragmentShader? _shader;

  @override
  void initState() {
    super.initState();
    _initShader(LiquidGlassShaderCache.cached);
    if (_program == null) {
      LiquidGlassShaderCache.load().then((ui.FragmentProgram? p) {
        if (mounted && p != null) {
          setState(() => _initShader(p));
        }
      });
    }
  }

  void _initShader(ui.FragmentProgram? program) {
    if (program == null || _program == program) return;
    _program = program;
    _shader?.dispose();
    _shader = program.fragmentShader();
  }

  @override
  void dispose() {
    _shader?.dispose();
    super.dispose();
  }

  double _targetDropletHeight() {
    if (widget.models.isEmpty) {
      return _emptyCapsuleHeight;
    }
    final double contentH = widget.models.length * _modelRowHeight + 12.0;
    return contentH.clamp(54.0, _maxListDropletHeight);
  }

  double _targetDropletWidth(double fullWidth) {
    if (widget.models.isEmpty) {
      return math.min(_emptyCapsuleWidth, fullWidth);
    }
    return fullWidth;
  }

  LiquidGlassGeometry _resolveGeometry(Size boxSize) {
    final double rawT = widget.dropletAnimation.value;
    final double t = rawT.clamp(0.0, 1.12);
    final double clampedT = rawT.clamp(0.0, 1.0);
    final double fullW = math.max(2.0, boxSize.width - 1.0);

    final Rect barRect = Rect.fromLTWH(0.5, 0.5, fullW, _mainCardHeight - 1.0);

    if (t <= 0.004) {
      return LiquidGlassGeometry(
        barRect: barRect,
        barRadius: 26.0,
        rimIntensity: 0.60,
        frostStrength: 0.40,
        rimAngleRad: 0.72,
        rimSpread: 0.06,
      );
    }

    final double targetH = _targetDropletHeight();
    final double targetW = _targetDropletWidth(fullW);
    final bool isEmpty = widget.models.isEmpty;

    // Fluid morph: emerges as a plump condensed liquid drop from inside the
    // lower edge of the parent card, stretches a glowing sminCubic neck, and
    // settles smoothly into a standalone crystal capsule.
    final double startW = isEmpty ? 64.0 : math.min(148.0, fullW * 0.48);
    final double startH = 34.0;
    final double dropW = ui.lerpDouble(startW, targetW, clampedT)!;
    final double dropH = ui.lerpDouble(startH, targetH, clampedT)!;

    // Slight horizontal personality: `选择主模型` flows softly right-aligned
    // (when compact empty droplet), `模型目录` flows left-aligned like `+ -> 照片`.
    final bool alignLeft = widget.renderedMode == _ModelDropletMode.catalog;
    final double targetLeft = isEmpty
        ? (alignLeft ? 0.5 : (fullW - targetW + 0.5))
        : 0.5;
    final double startCenterX = isEmpty
        ? (alignLeft ? 78.0 : fullW - 78.0)
        : (alignLeft ? fullW * 0.34 : fullW * 0.66);
    final double targetCenterX = targetLeft + targetW * 0.5;
    final double centerX = ui.lerpDouble(
      startCenterX,
      targetCenterX,
      clampedT,
    )!;

    final double startCenterY = _mainCardHeight - startH * 0.42;
    final double targetCenterY = _mainCardHeight + _dropletGap + targetH * 0.5;
    final double centerY = ui.lerpDouble(startCenterY, targetCenterY, t)!;

    final Rect menuRect = Rect.fromCenter(
      center: Offset(centerX, centerY),
      width: dropW.clamp(24.0, fullW),
      height: dropH.clamp(24.0, targetH + 8.0),
    );

    // Organic sminCubic liquid bridge peak mid-pull, pinching cleanly apart at t=1.
    final double bridgeEnv = math.sin(clampedT * math.pi);
    final double sminK = (bridgeEnv * 26.0 * (1.0 - 0.18 * clampedT)).clamp(
      0.0,
      26.0,
    );
    final double menuRadius = isEmpty
        ? math.min(dropH * 0.5, 23.0)
        : math.min(24.0, dropH * 0.5);

    return LiquidGlassGeometry(
      barRect: barRect,
      barRadius: 26.0,
      menuRect: menuRect,
      menuRadius: menuRadius,
      menuVisibility: (clampedT / 0.18).clamp(0.0, 1.0),
      sminK: sminK,
      timeRadians: clampedT * math.pi * 0.75,
      rimIntensity: 0.62,
      frostStrength: 0.39,
      rimAngleRad: 0.72,
      rimSpread: 0.06,
    );
  }

  @override
  Widget build(BuildContext context) {
    final double dpr = MediaQuery.devicePixelRatioOf(context);
    final bool isEmpty = widget.models.isEmpty;
    final double targetH = _targetDropletHeight();
    final bool alignLeft = widget.renderedMode == _ModelDropletMode.catalog;

    return AnimatedBuilder(
      animation: widget.dropletAnimation,
      builder: (BuildContext context, Widget? staticCardRows) {
        final double rawT = widget.dropletAnimation.value;
        final double clampedT = rawT.clamp(0.0, 1.0);
        final double extraSpace =
            (targetH + _dropletGap) * rawT.clamp(0.0, 1.06);
        final double totalHeight = _mainCardHeight + extraSpace;
        final double contentOpacity = ((clampedT - 0.24) / 0.52).clamp(
          0.0,
          1.0,
        );
        final double contentScale = (0.90 + 0.10 * clampedT).clamp(0.88, 1.02);

        return SizedBox(
          height: totalHeight,
          child: LiquidGlassBackdrop(
            shader: _shader,
            dpr: dpr,
            geometryBuilder: _resolveGeometry,
            repaint: widget.dropletAnimation,
            child: Stack(
              clipBehavior: Clip.none,
              children: <Widget>[
                // Top primary card: `选择主模型` + `模型目录`
                Positioned(
                  left: 0.0,
                  right: 0.0,
                  top: 0.0,
                  height: _mainCardHeight,
                  child: ClipRRect(
                    borderRadius: BorderRadius.circular(26.0),
                    child: staticCardRows!,
                  ),
                ),

                // Fluid emerging liquid droplet capsule below the card
                if (clampedT > 0.04)
                  Positioned(
                    left: 0.0,
                    right: 0.0,
                    top: _mainCardHeight + _dropletGap,
                    height: targetH,
                    child: IgnorePointer(
                      ignoring: widget.activeMode == _ModelDropletMode.closed,
                      child: Align(
                        alignment: isEmpty
                            ? (alignLeft
                                  ? Alignment.centerLeft
                                  : Alignment.centerRight)
                            : Alignment.topCenter,
                        child: Opacity(
                          opacity: contentOpacity,
                          child: Transform.scale(
                            scale: contentScale,
                            alignment: Alignment.topCenter,
                            child: SizedBox(
                              key: CustomizeScreen.dropletCapsuleKey,
                              width: isEmpty
                                  ? _emptyCapsuleWidth
                                  : double.infinity,
                              height: targetH,
                              child: ClipRRect(
                                borderRadius: BorderRadius.circular(
                                  isEmpty ? 23.0 : 24.0,
                                ),
                                child: isEmpty
                                    ? _buildEmptyDropletContent()
                                    : _buildModelsDropletContent(),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          ),
        );
      },
      child: Column(
        children: <Widget>[
          SizedBox(
            height: 55.0,
            child: _DropletTriggerRow(
              rowKey: CustomizeScreen.primaryModelRowKey,
              icon: const LunaSparkleStarGlyph(
                size: 19.5,
                color: LunaColors.pureWhite,
                filled: true,
              ),
              title: '选择主模型',
              value: widget.primaryModel.isEmpty ? '未选择' : widget.primaryModel,
              highlightValue: widget.primaryModel.isNotEmpty,
              isExpanded: widget.activeMode == _ModelDropletMode.pickPrimary,
              onTap: widget.onPrimaryRowTap,
            ),
          ),
          const LunaGlassCardDivider(indent: 50.0),
          SizedBox(
            height: 55.0,
            child: _DropletTriggerRow(
              rowKey: CustomizeScreen.modelCatalogRowKey,
              icon: const LunaCatalogGlyph(size: 18.5),
              title: '模型目录',
              value: '${widget.models.length}',
              isExpanded: widget.activeMode == _ModelDropletMode.catalog,
              onTap: widget.onCatalogRowTap,
            ),
          ),
          const LunaGlassCardDivider(indent: 50.0),
          Expanded(
            child: Padding(
              padding: const EdgeInsets.fromLTRB(18.0, 12.0, 16.0, 13.0),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisAlignment: MainAxisAlignment.spaceBetween,
                children: <Widget>[
                  Row(
                    children: <Widget>[
                      const LunaThinkingGlyph(size: 18.5),
                      const SizedBox(width: 12.0),
                      const Text(
                        '思考强度',
                        style: TextStyle(
                          color: LunaColors.pureWhite,
                          fontSize: 15.0,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                      const Spacer(),
                      Text(
                        LunaRustBridge.reasoningEffortLabel(
                          widget.reasoningEffort,
                        ),
                        style: const TextStyle(
                          color: LunaColors.primaryText,
                          fontSize: 13.0,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                    ],
                  ),
                  LunaSlidingLiquidSegment(
                    labels: CustomizeScreen.reasoningEfforts
                        .map(LunaRustBridge.reasoningEffortLabel)
                        .toList(growable: false),
                    selectedIndex: CustomizeScreen.reasoningEfforts.indexOf(
                      widget.reasoningEffort,
                    ),
                    accent: widget.accent,
                    height: 32.0,
                    fontSize: 11.4,
                    onSelected: (int idx) => widget.onSelectReasoningEffort(
                      CustomizeScreen.reasoningEfforts[idx],
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildEmptyDropletContent() {
    final String label = widget.renderedMode == _ModelDropletMode.pickPrimary
        ? '先获取模型'
        : '获取模型列表';
    return Material(
      color: Colors.transparent,
      child: InkWell(
        key: CustomizeScreen.dropletEmptyFetchKey,
        onTap: widget.isFetching ? null : widget.onRequestFetchModels,
        borderRadius: BorderRadius.circular(23.0),
        splashColor: const Color(0x18FFFFFF),
        highlightColor: const Color(0x0EFFFFFF),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 18.0),
          child: Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: <Widget>[
              const LunaRefreshGlyph(size: 16.5, color: LunaColors.pureWhite),
              const SizedBox(width: 8.0),
              Text(
                widget.isFetching ? '获取中' : label,
                style: const TextStyle(
                  color: LunaColors.pureWhite,
                  fontSize: 13.5,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildModelsDropletContent() {
    final bool showDelete = widget.renderedMode == _ModelDropletMode.catalog;
    return ListView.separated(
      padding: const EdgeInsets.symmetric(vertical: 6.0),
      physics: const BouncingScrollPhysics(),
      itemCount: widget.models.length,
      separatorBuilder: (_, _) => const Padding(
        padding: EdgeInsets.symmetric(horizontal: 18.0),
        child: Divider(height: 1.0, thickness: 0.6, color: Color(0x12FFFFFF)),
      ),
      itemBuilder: (BuildContext context, int index) {
        final ModelCatalogEntry entry = widget.models[index];
        final bool selected = entry.id == widget.primaryModel;
        return Material(
          color: Colors.transparent,
          child: InkWell(
            onTap: () => widget.onSelectModel(entry.id),
            splashColor: const Color(0x16FFFFFF),
            highlightColor: const Color(0x0CFFFFFF),
            child: SizedBox(
              height: _modelRowHeight,
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 16.0),
                child: Row(
                  children: <Widget>[
                    LunaSparkleStarGlyph(
                      size: 15.0,
                      color: selected
                          ? Color(
                              LunaRustBridge.appearanceConfig.value.accentColor,
                            )
                          : const Color(0x45FFFFFF),
                      filled: selected,
                    ),
                    const SizedBox(width: 11.0),
                    Expanded(
                      child: Text(
                        entry.id,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          color: selected
                              ? LunaColors.pureWhite
                              : LunaColors.primaryText,
                          fontSize: 14.0,
                          fontWeight: selected
                              ? FontWeight.w700
                              : FontWeight.w400,
                        ),
                      ),
                    ),
                    if (selected)
                      LunaCheckGlyph(size: 16.0, color: widget.accent),
                    if (showDelete)
                      GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onTap: () => widget.onDeleteModel(entry.id),
                        child: const Padding(
                          padding: EdgeInsets.only(
                            left: 10.0,
                            top: 6.0,
                            bottom: 6.0,
                          ),
                          child: LunaTrashGlyph(
                            size: 14.5,
                            color: Color(0x66FFFFFF),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}

class _DropletTriggerRow extends StatelessWidget {
  const _DropletTriggerRow({
    this.rowKey,
    required this.icon,
    required this.title,
    required this.value,
    this.highlightValue = false,
    required this.isExpanded,
    required this.onTap,
  });

  final Key? rowKey;
  final Widget icon;
  final String title;
  final String value;
  final bool highlightValue;
  final bool isExpanded;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return Material(
      color: Colors.transparent,
      child: InkWell(
        key: rowKey,
        onTap: onTap,
        splashColor: const Color(0x14FFFFFF),
        highlightColor: const Color(0x0BFFFFFF),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 18.0),
          child: Row(
            children: <Widget>[
              SizedBox(width: 22.0, child: Center(child: icon)),
              const SizedBox(width: 12.0),
              Text(
                title,
                style: const TextStyle(
                  color: LunaColors.pureWhite,
                  fontSize: 15.0,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(width: 12.0),
              Expanded(
                child: Text(
                  value,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  textAlign: TextAlign.end,
                  style: TextStyle(
                    color: highlightValue
                        ? LunaColors.primaryText
                        : const Color(0x78FFFFFF),
                    fontSize: 14.0,
                    fontWeight: highlightValue
                        ? FontWeight.w600
                        : FontWeight.w400,
                  ),
                ),
              ),
              const SizedBox(width: 6.0),
              AnimatedRotation(
                turns: isExpanded ? 0.25 : 0.0,
                duration: const Duration(milliseconds: 240),
                curve: const Cubic(0.22, 1.0, 0.36, 1.0),
                child: const LunaChevronRightGlyph(size: 15.0),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
