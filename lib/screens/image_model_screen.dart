import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';

enum _ImageDropletMode {
  closed,
  pickPrimary,
  catalog,
}

/// Fullscreen OLED Liquid Glass `生图模型` configuration screen.
///
/// Mirrors `文本模型`'s layout rhythm while tailored for image generation:
/// - Image wire protocols (`OpenAI` / `Gemini` / `Chat生图`)
/// - HTTPS-enforced API endpoint & encrypted Keystore key (or shared text key)
/// - `选择生图模型` + `模型目录` fluid `sminCubic` droplet capsules
/// - `生图质量` (`auto` / `low` / `medium` / `high`)
/// - Context section omitted; animated GIF & img2img are silently supported
///   under the hood.
class ImageModelConfigScreen extends StatefulWidget {
  const ImageModelConfigScreen({super.key});

  static const Key screenKey = Key('luna_image_model_screen');
  static const Key backButtonKey = Key('luna_image_model_back');
  static const Key saveButtonKey = Key('luna_image_model_save');
  static const Key baseUrlFieldKey = Key('luna_image_model_base_url');
  static const Key apiKeyFieldKey = Key('luna_image_model_api_key');
  static const Key primaryModelRowKey = Key('luna_image_model_primary');
  static const Key modelCatalogRowKey = Key('luna_image_model_catalog');
  static const Key fetchModelsButtonKey = Key('luna_image_model_fetch');
  static const Key testConnectionButtonKey = Key('luna_image_model_test');

  static const List<ImageApiProtocol> visibleProtocols = <ImageApiProtocol>[
    ImageApiProtocol.openAiImages,
    ImageApiProtocol.geminiImage,
  ];

  static const List<ImageQuality> qualities = <ImageQuality>[
    ImageQuality.auto,
    ImageQuality.low,
    ImageQuality.medium,
    ImageQuality.high,
  ];

  @override
  State<ImageModelConfigScreen> createState() => _ImageModelConfigScreenState();
}

class _ImageModelConfigScreenState extends State<ImageModelConfigScreen>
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
  late final AnimationController _spinController;
  late final AnimationController _dropletController;
  late final Listenable _pageTransformRepaint;

  late ImageApiProtocol _protocol;
  late String _primaryModel;
  late List<ModelCatalogEntry> _models;
  late ImageQuality _quality;
  bool _hasSavedApiKey = false;
  bool _inheritsTextKey = false;
  String _savedKeyPreview = '';

  bool _obscureApiKey = true;
  bool _isSaving = false;
  bool _isFetchingModels = false;
  bool _isTestingConnection = false;

  _ImageDropletMode _dropletMode = _ImageDropletMode.closed;
  _ImageDropletMode _renderedDropletMode = _ImageDropletMode.pickPrimary;
  int _dropletAnimGen = 0;

  late EndpointValidationDto _endpointCheck;

  bool get _isDropletOpen => _dropletMode != _ImageDropletMode.closed;

  @override
  void initState() {
    super.initState();
    final ImageProviderConfigDto initial =
        LunaRustBridge.imageProviderConfig.value;
    _protocol = initial.protocol;
    _primaryModel = initial.primaryModel;
    _models = List<ModelCatalogEntry>.from(initial.models);
    _quality = initial.quality;
    _hasSavedApiKey = initial.hasApiKey;
    _inheritsTextKey = initial.inheritsTextApiKey;
    _savedKeyPreview = initial.apiKeyPreview;

    _baseUrlController = TextEditingController(text: initial.baseUrl)
      ..addListener(_handleBaseUrlChanged);
    _apiKeyController = TextEditingController()
      ..addListener(() => setState(() {}));

    _endpointCheck = LunaRustBridge.validateImageEndpoint(
      protocol: _protocol,
      rawBaseUrl: _baseUrlController.text,
    );

    _spinController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 900),
    );
    _dropletController = AnimationController.unbounded(
      vsync: this,
      value: 0.0,
    );
    _pageTransformRepaint = Listenable.merge(<Listenable>[
      _scrollController,
      _dropletController,
    ]);
  }

  @override
  void dispose() {
    _baseUrlController.removeListener(_handleBaseUrlChanged);
    _baseUrlController.dispose();
    _apiKeyController.dispose();
    _scrollController.dispose();
    _spinController.dispose();
    _dropletController.dispose();
    super.dispose();
  }

  void _handleBaseUrlChanged() {
    final EndpointValidationDto nextCheck =
        LunaRustBridge.validateImageEndpoint(
          protocol: _protocol,
          rawBaseUrl: _baseUrlController.text,
        );
    setState(() => _endpointCheck = nextCheck);
  }

  void _selectProtocol(ImageApiProtocol nextProtocol) {
    if (nextProtocol == _protocol) return;
    HapticFeedback.selectionClick();
    final String prevDefault = LunaRustBridge.imageProtocolDefaultBaseUrl(
      _protocol,
    );
    final String nextDefault = LunaRustBridge.imageProtocolDefaultBaseUrl(
      nextProtocol,
    );
    final String currentText = _baseUrlController.text.trim();
    setState(() => _protocol = nextProtocol);
    if (currentText.isEmpty || currentText == prevDefault) {
      _baseUrlController.text = nextDefault;
      _baseUrlController.selection = TextSelection.collapsed(
        offset: nextDefault.length,
      );
    } else {
      _handleBaseUrlChanged();
    }
  }

  void _toggleDroplet(_ImageDropletMode target) {
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    if (_dropletMode == target) {
      _closeDroplet();
      return;
    }
    setState(() {
      _dropletMode = target;
      _renderedDropletMode = target;
    });
    final int gen = ++_dropletAnimGen;
    final double start = _dropletController.value.clamp(0.0, 1.0);
    _dropletController
        .animateWith(
          SpringSimulation(
            _dropletOpenSpring,
            start,
            1.0,
            2.4,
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
    setState(() => _dropletMode = _ImageDropletMode.closed);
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
          if (mounted && gen == _dropletAnimGen && !_isDropletOpen) {
            _dropletController.value = 0.0;
          }
        });
  }

  Future<void> _saveConfig() async {
    FocusManager.instance.primaryFocus?.unfocus();
    if (_isSaving) return;
    if (!_endpointCheck.isValid) {
      showLunaToast(context, _endpointCheck.errorMessage, isError: true);
      return;
    }

    setState(() => _isSaving = true);
    try {
      final ImageProviderConfigDto saved =
          await LunaRustBridge.saveImageConfiguration(
            protocol: _protocol,
            baseUrl: _baseUrlController.text,
            primaryModel: _primaryModel,
            models: _models,
            quality: _quality,
            newApiKey: _apiKeyController.text.trim().isEmpty
                ? null
                : _apiKeyController.text.trim(),
          );
      if (!mounted) return;
      _apiKeyController.clear();
      setState(() {
        _baseUrlController.text = saved.baseUrl;
        _primaryModel = saved.primaryModel;
        _models = List<ModelCatalogEntry>.from(saved.models);
        _quality = saved.quality;
        _hasSavedApiKey = saved.hasApiKey;
        _inheritsTextKey = saved.inheritsTextApiKey;
        _savedKeyPreview = saved.apiKeyPreview;
      });
      HapticFeedback.lightImpact();
      showLunaToast(context, '已保存生图配置');
    } catch (error) {
      if (mounted) {
        showLunaToast(context, '保存失败：$error', isError: true);
      }
    } finally {
      if (mounted) setState(() => _isSaving = false);
    }
  }

  Future<void> _clearDedicatedKey() async {
    HapticFeedback.lightImpact();
    await LunaRustBridge.deleteSavedImageApiKey();
    if (!mounted) return;
    _apiKeyController.clear();
    final ImageProviderConfigDto cur = LunaRustBridge.imageProviderConfig.value;
    setState(() {
      _hasSavedApiKey = cur.hasApiKey;
      _inheritsTextKey = cur.inheritsTextApiKey;
      _savedKeyPreview = cur.apiKeyPreview;
    });
    showLunaToast(context, '已清除独立生图密钥');
  }

  Future<void> _fetchModels() async {
    FocusManager.instance.primaryFocus?.unfocus();
    if (_isFetchingModels) return;
    if (!_endpointCheck.isValid) {
      showLunaToast(context, _endpointCheck.errorMessage, isError: true);
      return;
    }

    setState(() => _isFetchingModels = true);
    _spinController.repeat();
    try {
      final FetchModelsResultDto res =
          await LunaRustBridge.fetchImageModelsList(
            protocol: _protocol,
            baseUrl: _baseUrlController.text,
            apiKeyOverride: _apiKeyController.text.trim(),
          );
      if (!mounted) return;
      if (res.ok) {
        final List<ModelCatalogEntry> merged = <ModelCatalogEntry>[
          ..._models.where((ModelCatalogEntry m) => m.isManual),
          ...res.models.where(
            (ModelCatalogEntry remote) =>
                !_models.any((ModelCatalogEntry m) => m.id == remote.id && m.isManual),
          ),
        ];
        setState(() {
          _models = merged;
          if (_primaryModel.isEmpty && merged.isNotEmpty) {
            _primaryModel = merged.first.id;
          }
        });
        HapticFeedback.lightImpact();
        showLunaToast(context, '已获取 ${res.models.length} 个模型');
      } else {
        showLunaToast(context, res.message, isError: true);
      }
    } finally {
      _spinController
        ..stop()
        ..value = 0.0;
      if (mounted) setState(() => _isFetchingModels = false);
    }
  }

  Future<void> _testConnection() async {
    FocusManager.instance.primaryFocus?.unfocus();
    if (_isTestingConnection) return;
    if (!_endpointCheck.isValid) {
      showLunaToast(context, _endpointCheck.errorMessage, isError: true);
      return;
    }

    setState(() => _isTestingConnection = true);
    try {
      final ConnectionTestResultDto res =
          await LunaRustBridge.testImageConnection(
            protocol: _protocol,
            baseUrl: _baseUrlController.text,
            modelId: _primaryModel,
            apiKeyOverride: _apiKeyController.text.trim(),
          );
      if (!mounted) return;
      HapticFeedback.lightImpact();
      showLunaToast(context, res.message, isError: !res.ok);
    } finally {
      if (mounted) setState(() => _isTestingConnection = false);
    }
  }

  Future<void> _showAddManualModelDialog() async {
    final TextEditingController ctrl = TextEditingController();
    final String? added = await showGeneralDialog<String>(
      context: context,
      barrierDismissible: true,
      barrierLabel: '关闭',
      barrierColor: const Color(0xBB000000),
      transitionDuration: const Duration(milliseconds: 260),
      pageBuilder: (BuildContext dialogContext, _, _) {
        return Center(
          child: Dialog(
            backgroundColor: Colors.transparent,
            insetPadding: const EdgeInsets.symmetric(horizontal: 28.0),
            child: LiquidGlassCard(
              borderRadius: 26.0,
              rimIntensity: 0.62,
              frostStrength: 0.42,
              padding: const EdgeInsets.fromLTRB(20.0, 20.0, 20.0, 16.0),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  const Text(
                    '手动添加生图模型',
                    style: TextStyle(
                      color: LunaColors.pureWhite,
                      fontSize: 16.0,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                  const SizedBox(height: 12.0),
                  Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14.0,
                      vertical: 4.0,
                    ),
                    decoration: BoxDecoration(
                      color: const Color(0x14FFFFFF),
                      borderRadius: BorderRadius.circular(16.0),
                    ),
                    child: TextField(
                      controller: ctrl,
                      autofocus: true,
                      textInputAction: TextInputAction.done,
                      onSubmitted: (String v) =>
                          Navigator.of(dialogContext).pop(v.trim()),
                      style: const TextStyle(
                        color: LunaColors.pureWhite,
                        fontSize: 14.5,
                      ),
                      decoration: const InputDecoration(
                        border: InputBorder.none,
                        hintText: '例如 gpt-image-1 / gemini-2.5-flash-image',
                        hintStyle: TextStyle(
                          color: Color(0x4AFFFFFF),
                          fontSize: 13.5,
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(height: 16.0),
                  Row(
                    children: <Widget>[
                      Expanded(
                        child: GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onTap: () => Navigator.of(dialogContext).pop(),
                          child: Container(
                            height: 40.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color: const Color(0x14FFFFFF),
                              borderRadius: BorderRadius.circular(20.0),
                            ),
                            child: const Text(
                              '取消',
                              style: TextStyle(
                                color: Color(0xAAFFFFFF),
                                fontSize: 14.0,
                              ),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 10.0),
                      Expanded(
                        child: GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onTap: () =>
                              Navigator.of(dialogContext).pop(ctrl.text.trim()),
                          child: Container(
                            height: 40.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color: const Color(0x28FFFFFF),
                              borderRadius: BorderRadius.circular(20.0),
                            ),
                            child: const Text(
                              '添加',
                              style: TextStyle(
                                color: LunaColors.pureWhite,
                                fontSize: 14.0,
                                fontWeight: FontWeight.w700,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
    ctrl.dispose();
    if (added != null && added.isNotEmpty) {
      setState(() {
        if (!_models.any((ModelCatalogEntry m) => m.id == added)) {
          _models.insert(
            0,
            ModelCatalogEntry(
              id: added,
              displayName: added,
              ownedBy: 'manual',
              isManual: true,
            ),
          );
        }
        _primaryModel = added;
      });
    }
  }

  Widget _buildDropletPanel() {
    final bool isCatalog = _renderedDropletMode == _ImageDropletMode.catalog;
    return AnimatedBuilder(
      animation: _dropletController,
      builder: (BuildContext context, _) {
        final double raw = _dropletController.value;
        final double t = raw.clamp(0.0, 1.0);
        if (t <= 0.005) return const SizedBox.shrink();
        final double opacity = ((t - 0.05) / 0.45).clamp(0.0, 1.0);
        return ClipRect(
          child: Align(
            alignment: Alignment.topCenter,
            heightFactor: t,
            child: Opacity(
              opacity: opacity,
              child: Padding(
                padding: const EdgeInsets.fromLTRB(14.0, 4.0, 14.0, 12.0),
                child: Container(
                  decoration: BoxDecoration(
                    color: const Color(0xFF101012),
                    borderRadius: BorderRadius.circular(18.0),
                    border: Border.all(
                      color: const Color(0x20FFFFFF),
                      width: 0.75,
                    ),
                  ),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      if (_models.isEmpty)
                        Padding(
                          padding: const EdgeInsets.all(14.0),
                          child: Row(
                            children: <Widget>[
                              const Expanded(
                                child: Text(
                                  '尚未拉取模型，可点击获取或手动添加',
                                  style: TextStyle(
                                    color: Color(0x78FFFFFF),
                                    fontSize: 13.0,
                                  ),
                                ),
                              ),
                              GestureDetector(
                                onTap: _showAddManualModelDialog,
                                child: Text(
                                  '手动添加',
                                  style: TextStyle(
                                    color: Color(
                                      LunaRustBridge
                                          .appearanceConfig
                                          .value
                                          .accentColor,
                                    ),
                                    fontSize: 13.0,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                              ),
                            ],
                          ),
                        )
                      else ...<Widget>[
                        ConstrainedBox(
                          constraints: const BoxConstraints(maxHeight: 220.0),
                          child: ListView.separated(
                            shrinkWrap: true,
                            padding: const EdgeInsets.symmetric(vertical: 4.0),
                            itemCount: _models.length,
                            separatorBuilder: (_, _) =>
                                const LunaGlassCardDivider(),
                            itemBuilder: (BuildContext ctx, int idx) {
                              final ModelCatalogEntry entry = _models[idx];
                              final bool selected = entry.id == _primaryModel;
                              return InkWell(
                                onTap: () {
                                  HapticFeedback.selectionClick();
                                  setState(() => _primaryModel = entry.id);
                                  _closeDroplet();
                                },
                                child: Padding(
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 14.0,
                                    vertical: 11.0,
                                  ),
                                  child: Row(
                                    children: <Widget>[
                                      Expanded(
                                        child: Text(
                                          entry.id,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: TextStyle(
                                            color: selected
                                                ? LunaColors.pureWhite
                                                : const Color(0xC2FFFFFF),
                                            fontSize: 14.0,
                                            fontWeight: selected
                                                ? FontWeight.w600
                                                : FontWeight.w400,
                                          ),
                                        ),
                                      ),
                                      if (selected)
                                        LunaCheckGlyph(
                                          size: 16.0,
                                          color: Color(
                                            LunaRustBridge
                                                .appearanceConfig
                                                .value
                                                .accentColor,
                                          ),
                                        )
                                      else if (isCatalog)
                                        GestureDetector(
                                          onTap: () {
                                            setState(() {
                                              _models.removeAt(idx);
                                            });
                                          },
                                          child: const Padding(
                                            padding: EdgeInsets.only(left: 8.0),
                                            child: LunaTrashGlyph(
                                              size: 15.0,
                                              color: Color(0x78FFFFFF),
                                            ),
                                          ),
                                        ),
                                    ],
                                  ),
                                ),
                              );
                            },
                          ),
                        ),
                        const LunaGlassCardDivider(),
                        InkWell(
                          onTap: _showAddManualModelDialog,
                          child: Padding(
                            padding: const EdgeInsets.symmetric(vertical: 11.0),
                            child: Center(
                              child: Text(
                                '+ 手动添加模型',
                                style: TextStyle(
                                  color: Color(
                                    LunaRustBridge
                                        .appearanceConfig
                                        .value
                                        .accentColor,
                                  ),
                                  fontSize: 13.5,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                            ),
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safe = MediaQuery.paddingOf(context);
    final double headerClearance = safe.top + 82.0;
    final Color accent = Color(LunaRustBridge.appearanceConfig.value.accentColor);
    final int rawProtoIdx =
        ImageModelConfigScreen.visibleProtocols.indexOf(_protocol);
    final int selectedProtocolIdx = rawProtoIdx < 0 ? 0 : rawProtoIdx;
    final int selectedQualityIdx =
        ImageModelConfigScreen.qualities.indexOf(_quality);

    return Scaffold(
      key: ImageModelConfigScreen.screenKey,
      backgroundColor: LunaColors.pureBlack,
      body: LunaPageBackdrop(
        isChat: false,
        child: Stack(
          children: <Widget>[
            Positioned.fill(
              child: LiquidGlassTransformScope(
                repaint: _pageTransformRepaint,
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
                    // Card 1: Image API Protocol + Endpoint + Key
                    LiquidGlassCard(
                      borderRadius: 26.0,
                      rimIntensity: 0.62,
                      frostStrength: 0.38,
                      rimAngleRad: -0.34,
                      rimSpread: -0.04,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: <Widget>[
                          Padding(
                            padding: const EdgeInsets.fromLTRB(
                              18.0,
                              16.0,
                              18.0,
                              14.0,
                            ),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: <Widget>[
                                const Row(
                                  children: <Widget>[
                                    LunaProtocolGlyph(size: 19.0),
                                    SizedBox(width: 12.0),
                                    Text(
                                      '生图协议',
                                      style: TextStyle(
                                        color: LunaColors.pureWhite,
                                        fontSize: 15.5,
                                        fontWeight: FontWeight.w500,
                                      ),
                                    ),
                                  ],
                                ),
                                const SizedBox(height: 12.0),
                                LunaSlidingLiquidSegment(
                                  labels: ImageModelConfigScreen.visibleProtocols
                                      .map(
                                        LunaRustBridge.imageProtocolShortLabel,
                                      )
                                      .toList(growable: false),
                                  selectedIndex: selectedProtocolIdx,
                                  accent: accent,
                                  height: 38.0,
                                  fontSize: 13.0,
                                  onSelected: (int idx) => _selectProtocol(
                                    ImageModelConfigScreen.visibleProtocols[idx],
                                  ),
                                ),
                              ],
                            ),
                          ),
                          const LunaGlassCardDivider(),
                          Padding(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 18.0,
                              vertical: 4.0,
                            ),
                            child: Row(
                              children: <Widget>[
                                const LunaGlobeLinkGlyph(size: 19.0),
                                const SizedBox(width: 12.0),
                                const Text(
                                  'API 地址',
                                  style: TextStyle(
                                    color: LunaColors.pureWhite,
                                    fontSize: 15.0,
                                    fontWeight: FontWeight.w500,
                                  ),
                                ),
                                const SizedBox(width: 12.0),
                                Expanded(
                                  child: TextField(
                                    key: ImageModelConfigScreen.baseUrlFieldKey,
                                    controller: _baseUrlController,
                                    textAlign: TextAlign.right,
                                    keyboardType: TextInputType.url,
                                    style: const TextStyle(
                                      color: Color(0xD8FFFFFF),
                                      fontSize: 14.0,
                                    ),
                                    decoration: const InputDecoration(
                                      border: InputBorder.none,
                                      hintText: 'https://api.openai.com/v1',
                                      hintStyle: TextStyle(
                                        color: Color(0x45FFFFFF),
                                        fontSize: 13.5,
                                      ),
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ),
                          if (!_endpointCheck.isValid)
                            Padding(
                              padding: const EdgeInsets.fromLTRB(
                                18.0,
                                0.0,
                                18.0,
                                10.0,
                              ),
                              child: Text(
                                _endpointCheck.errorMessage,
                                style: const TextStyle(
                                  color: Color(0xFFD6737D),
                                  fontSize: 12.0,
                                ),
                              ),
                            ),
                          const LunaGlassCardDivider(),
                          Padding(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 18.0,
                              vertical: 4.0,
                            ),
                            child: Row(
                              children: <Widget>[
                                const LunaKeyGlyph(size: 19.0),
                                const SizedBox(width: 12.0),
                                const Text(
                                  'API 密钥',
                                  style: TextStyle(
                                    color: LunaColors.pureWhite,
                                    fontSize: 15.0,
                                    fontWeight: FontWeight.w500,
                                  ),
                                ),
                                const SizedBox(width: 10.0),
                                Expanded(
                                  child: TextField(
                                    key: ImageModelConfigScreen.apiKeyFieldKey,
                                    controller: _apiKeyController,
                                    obscureText: _obscureApiKey,
                                    textAlign: TextAlign.right,
                                    style: const TextStyle(
                                      color: Color(0xD8FFFFFF),
                                      fontSize: 14.0,
                                    ),
                                    decoration: InputDecoration(
                                      border: InputBorder.none,
                                      hintText: _hasSavedApiKey
                                          ? (_inheritsTextKey
                                                ? '复用文本密钥 ($_savedKeyPreview)'
                                                : _savedKeyPreview)
                                          : '留空则复用文本模型密钥',
                                      hintStyle: TextStyle(
                                        color: _hasSavedApiKey
                                            ? const Color(0xFF6CD4A0)
                                            : const Color(0x45FFFFFF),
                                        fontSize: 13.0,
                                      ),
                                    ),
                                  ),
                                ),
                                GestureDetector(
                                  onTap: () => setState(
                                    () => _obscureApiKey = !_obscureApiKey,
                                  ),
                                  child: Padding(
                                    padding: const EdgeInsets.all(6.0),
                                    child: LunaEyeGlyph(
                                      size: 17.5,
                                      obscured: _obscureApiKey,
                                      color: const Color(0x88FFFFFF),
                                    ),
                                  ),
                                ),
                                if (_hasSavedApiKey && !_inheritsTextKey)
                                  GestureDetector(
                                    onTap: _clearDedicatedKey,
                                    child: const Padding(
                                      padding: EdgeInsets.all(6.0),
                                      child: LunaTrashGlyph(
                                        size: 17.0,
                                        color: Color(0x88FFFFFF),
                                      ),
                                    ),
                                  ),
                              ],
                            ),
                          ),
                        ],
                      ),
                    ),

                    const SizedBox(height: 16.0),

                    // Card 2: Model Picker + Catalog + Image Quality (`auto/low/medium/high`)
                    // Context card intentionally omitted per spec.
                    LiquidGlassCard(
                      borderRadius: 26.0,
                      rimIntensity: 0.60,
                      frostStrength: 0.36,
                      rimAngleRad: 0.28,
                      rimSpread: 0.04,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: <Widget>[
                          InkWell(
                            key: ImageModelConfigScreen.primaryModelRowKey,
                            onTap: () =>
                                _toggleDroplet(_ImageDropletMode.pickPrimary),
                            child: Padding(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 18.0,
                                vertical: 16.0,
                              ),
                              child: Row(
                                children: <Widget>[
                                  LunaSparkleStarGlyph(
                                    size: 19.5,
                                    color: accent,
                                  ),
                                  const SizedBox(width: 12.0),
                                  const Text(
                                    '选择生图模型',
                                    style: TextStyle(
                                      color: LunaColors.pureWhite,
                                      fontSize: 15.5,
                                      fontWeight: FontWeight.w500,
                                    ),
                                  ),
                                  const SizedBox(width: 10.0),
                                  Expanded(
                                    child: Text(
                                      _primaryModel.isEmpty
                                          ? '未选择'
                                          : _primaryModel,
                                      textAlign: TextAlign.right,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        color: _primaryModel.isEmpty
                                            ? const Color(0x66FFFFFF)
                                            : accent,
                                        fontSize: 14.0,
                                        fontWeight: FontWeight.w500,
                                      ),
                                    ),
                                  ),
                                  const SizedBox(width: 6.0),
                                  const LunaChevronRightGlyph(
                                    size: 14.0,
                                    color: Color(0x66FFFFFF),
                                  ),
                                ],
                              ),
                            ),
                          ),
                          if (_renderedDropletMode ==
                              _ImageDropletMode.pickPrimary)
                            _buildDropletPanel(),
                          const LunaGlassCardDivider(),
                          InkWell(
                            key: ImageModelConfigScreen.modelCatalogRowKey,
                            onTap: () =>
                                _toggleDroplet(_ImageDropletMode.catalog),
                            child: Padding(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 18.0,
                                vertical: 16.0,
                              ),
                              child: Row(
                                children: <Widget>[
                                  const LunaCatalogGlyph(size: 19.0),
                                  const SizedBox(width: 12.0),
                                  const Text(
                                    '模型目录',
                                    style: TextStyle(
                                      color: LunaColors.pureWhite,
                                      fontSize: 15.5,
                                      fontWeight: FontWeight.w500,
                                    ),
                                  ),
                                  const Spacer(),
                                  Text(
                                    '${_models.length}',
                                    style: const TextStyle(
                                      color: Color(0x8AFFFFFF),
                                      fontSize: 14.0,
                                    ),
                                  ),
                                  const SizedBox(width: 6.0),
                                  const LunaChevronRightGlyph(
                                    size: 14.0,
                                    color: Color(0x66FFFFFF),
                                  ),
                                ],
                              ),
                            ),
                          ),
                          if (_renderedDropletMode == _ImageDropletMode.catalog)
                            _buildDropletPanel(),
                          const LunaGlassCardDivider(),
                          Padding(
                            padding: const EdgeInsets.fromLTRB(
                              18.0,
                              15.0,
                              18.0,
                              16.0,
                            ),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: <Widget>[
                                Row(
                                  children: <Widget>[
                                    const LunaPhotoGlyph(size: 19.0),
                                    const SizedBox(width: 12.0),
                                    const Text(
                                      '生图质量',
                                      style: TextStyle(
                                        color: LunaColors.pureWhite,
                                        fontSize: 15.5,
                                        fontWeight: FontWeight.w500,
                                      ),
                                    ),
                                    const Spacer(),
                                    Text(
                                      LunaRustBridge.imageQualityLabel(_quality),
                                      style: TextStyle(
                                        color: accent,
                                        fontSize: 14.0,
                                        fontWeight: FontWeight.w600,
                                      ),
                                    ),
                                  ],
                                ),
                                const SizedBox(height: 12.0),
                                LunaSlidingLiquidSegment(
                                  labels: ImageModelConfigScreen.qualities
                                      .map(LunaRustBridge.imageQualityLabel)
                                      .toList(growable: false),
                                  selectedIndex: selectedQualityIdx,
                                  accent: accent,
                                  height: 38.0,
                                  fontSize: 13.0,
                                  onSelected: (int idx) {
                                    HapticFeedback.selectionClick();
                                    setState(
                                      () => _quality =
                                          ImageModelConfigScreen.qualities[idx],
                                    );
                                  },
                                ),
                              ],
                            ),
                          ),
                        ],
                      ),
                    ),

                    const SizedBox(height: 16.0),

                    // Bottom action pills: `获取模型` + `测试连接`
                    Row(
                      children: <Widget>[
                        Expanded(
                          child: LiquidGlassCard(
                            borderRadius: 24.0,
                            rimIntensity: 0.62,
                            frostStrength: 0.36,
                            rimAngleRad: -0.22,
                            interactive: true,
                            onTap: _fetchModels,
                            child: SizedBox(
                              key: ImageModelConfigScreen.fetchModelsButtonKey,
                              height: 52.0,
                              child: Row(
                                mainAxisAlignment: MainAxisAlignment.center,
                                children: <Widget>[
                                  AnimatedBuilder(
                                    animation: _spinController,
                                    builder: (BuildContext ctx, Widget? child) {
                                      return Transform.rotate(
                                        angle:
                                            _spinController.value *
                                            math.pi *
                                            2.0,
                                        child: child,
                                      );
                                    },
                                    child: const LunaRefreshGlyph(
                                      size: 18.0,
                                      color: LunaColors.pureWhite,
                                    ),
                                  ),
                                  const SizedBox(width: 9.0),
                                  Text(
                                    _isFetchingModels ? '获取中…' : '获取模型',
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
                        ),
                        const SizedBox(width: 12.0),
                        Expanded(
                          child: LiquidGlassCard(
                            borderRadius: 24.0,
                            rimIntensity: 0.62,
                            frostStrength: 0.36,
                            rimAngleRad: 0.24,
                            interactive: true,
                            onTap: _testConnection,
                            child: SizedBox(
                              key:
                                  ImageModelConfigScreen.testConnectionButtonKey,
                              height: 52.0,
                              child: Row(
                                mainAxisAlignment: MainAxisAlignment.center,
                                children: <Widget>[
                                  const LunaPulseBoltGlyph(
                                    size: 18.0,
                                    color: LunaColors.pureWhite,
                                  ),
                                  const SizedBox(width: 9.0),
                                  Text(
                                    _isTestingConnection ? '测试中…' : '测试连接',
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
                        ),
                      ],
                    ),
                  ],
                ),
              ),
            ),

            // Top floating Liquid Glass header (`生图模型` + pure-white checkmark save).
            Positioned(
              left: 0.0,
              right: 0.0,
              top: 0.0,
              child: LunaGlassPageHeader(
                title: '生图模型',
                backButtonKey: ImageModelConfigScreen.backButtonKey,
                backRimAngleRad: -0.28,
                onBack: () => Navigator.of(context).maybePop(),
                trailing: LiquidGlassCircleButton(
                  key: ImageModelConfigScreen.saveButtonKey,
                  size: 46.0,
                  rimIntensity: 0.68,
                  rimAngleRad: 0.52,
                  rimSpread: 0.06,
                  motion: LiquidButtonMotion.composeJelly,
                  semanticsLabel: '保存生图配置',
                  onTap: _saveConfig,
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
    );
  }
}
