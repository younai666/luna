import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/model_config_controls.dart';
import 'package:luna/widgets/luna_text_menu.dart';
import 'package:luna/services/luna_model_keys.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_model_key_island.dart';

/// Fullscreen OLED Liquid Glass `生图模型` configuration screen.
///
/// Mirrors `文本模型`'s layout rhythm while tailored for image generation:
/// - Image wire protocols (`OpenAI` / `Gemini` / `Chat生图`)
/// - HTTP(S) API endpoint & optional encrypted Keystore key (or shared text key)
/// - `选择生图模型` + `模型目录` fluid `sminCubic` droplet capsules
/// - `生图质量` (`auto` / `low` / `medium` / `high`)
/// - Context section omitted; animated GIF & img2img are silently supported
///   under the hood.
class ImageModelConfigScreen extends StatefulWidget {
  const ImageModelConfigScreen({super.key, this.cardId});

  final String? cardId;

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
    with TickerProviderStateMixin, ModelDropletState<ImageModelConfigScreen> {
  final ScrollController _scrollController = ScrollController();
  late final _cardId = widget.cardId ?? LunaRustBridge.activeCharacterCard.id;
  late final TextEditingController _baseUrlController;
  late final TextEditingController _apiKeyController;
  late final AnimationController _spinController;
  late final Listenable _pageTransformRepaint;

  late ImageApiProtocol _protocol;
  late String _primaryModel;
  late List<ModelCatalogEntry> _models;
  late ImageQuality _quality;
  bool _isSaving = false;
  bool _isFetchingModels = false;
  bool _isTestingConnection = false;

  late EndpointValidationDto _endpointCheck;

  @override
  void initState() {
    super.initState();
    final ImageProviderConfigDto initial = LunaRustBridge.imageModelFor(_cardId)
        .value;
    _protocol = initial.protocol;
    _primaryModel = initial.primaryModel;
    _models = List<ModelCatalogEntry>.from(initial.models);
    _quality = initial.quality;

    _baseUrlController = TextEditingController(text: initial.baseUrl)
      ..addListener(_handleBaseUrlChanged);
    _apiKeyController = TextEditingController();

    _endpointCheck = _validateBaseUrl();

    _spinController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 900),
    );
    _pageTransformRepaint = Listenable.merge(<Listenable>[
      _scrollController,
      dropletController,
    ]);
  }

  @override
  void dispose() {
    _baseUrlController.removeListener(_handleBaseUrlChanged);
    _baseUrlController.dispose();
    _apiKeyController.dispose();
    _scrollController.dispose();
    _spinController.dispose();
    super.dispose();
  }

  EndpointValidationDto _validateBaseUrl() => validateModelEndpoint(
    _protocol,
    _baseUrlController,
    LunaRustBridge.validateImageEndpoint,
  );

  void _handleBaseUrlChanged() {
    final next = _validateBaseUrl();
    setState(() => _endpointCheck = next);
  }

  void _selectProtocol(ImageApiProtocol nextProtocol) => selectModelProtocol(
    current: _protocol,
    next: nextProtocol,
    controller: _baseUrlController,
    defaultUrl: LunaRustBridge.imageProtocolDefaultBaseUrl,
    onSelect: (protocol) => setState(() => _protocol = protocol),
    revalidate: _handleBaseUrlChanged,
    cursorAtEnd: true,
  );

  Future<void> _saveConfig() async {
    FocusManager.instance.primaryFocus?.unfocus();
    if (_isSaving) return;
    if (!confirmModelEndpoint(context, _endpointCheck)) return;

    setState(() => _isSaving = true);
    try {
      final enteredKey = _apiKeyController.text.trim();
      final ImageProviderConfigDto saved =
          await LunaRustBridge.saveImageConfiguration(
            cardId: _cardId,
            protocol: _protocol,
            baseUrl: _baseUrlController.text,
            primaryModel: _primaryModel,
            models: _models,
            quality: _quality,
            newApiKey: enteredKey.isEmpty ? null : enteredKey,
          );
      if (!mounted) return;
      _apiKeyController.clear();
      setState(() {
        _baseUrlController.text = saved.baseUrl;
        _primaryModel = saved.primaryModel;
        _models = List<ModelCatalogEntry>.from(saved.models);
        _quality = saved.quality;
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

  Future<void> _fetchModels() async {
    FocusManager.instance.primaryFocus?.unfocus();
    if (_isFetchingModels) return;
    if (!confirmModelEndpoint(context, _endpointCheck)) return;

    final protocol = _protocol;
    final baseUrl = _endpointCheck.normalizedBaseUrl;
    setState(() => _isFetchingModels = true);
    _spinController.repeat();
    try {
      final FetchModelsResultDto res =
          await LunaRustBridge.fetchImageModelsList(
            cardId: _cardId,
            protocol: protocol,
            baseUrl: baseUrl,
            apiKeyOverride: _apiKeyController.text.trim(),
          );
      if (!mounted ||
          _protocol != protocol ||
          _endpointCheck.normalizedBaseUrl != baseUrl) {
        return;
      }
      if (res.ok) {
        final merged = mergeModelCatalog(
          _models,
          res.models,
          preferManual: true,
        );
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
      if (mounted) {
        _spinController
          ..stop()
          ..value = 0.0;
        setState(() => _isFetchingModels = false);
      }
    }
  }

  Future<void> _testConnection() async {
    FocusManager.instance.primaryFocus?.unfocus();
    if (_isTestingConnection) return;
    if (!confirmModelEndpoint(context, _endpointCheck)) return;

    setState(() => _isTestingConnection = true);
    try {
      final ConnectionTestResultDto res =
          await LunaRustBridge.testImageConnection(
            cardId: _cardId,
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

  Future<void> _showAddManualModelDialog(BuildContext anchor) async {
    final ctrl = TextEditingController();
    final added = await showLunaGlassPopup<String>(
      anchor,
      builder: (context) {
        return Center(
          child: Dialog(
            backgroundColor: Colors.transparent,
            insetPadding: const EdgeInsets.symmetric(horizontal: 28.0),
            child: LiquidGlassCard(
              fillOpacity: .88,
              borderRadius: 26.0,
              rimIntensity: 0.62,
              frostStrength: 0.42,
              padding: const EdgeInsets.fromLTRB(20.0, 20.0, 20.0, 16.0),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(
                    '手动添加生图模型',
                    style: TextStyle(
                      color: LunaBackdropStyle.glassForegroundOf(context),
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
                      color: LunaBackdropStyle.glassForegroundOf(context)
                          .withAlpha(0x14),
                      borderRadius: BorderRadius.circular(16.0),
                    ),
                    child: TextField(
                      contextMenuBuilder: buildLunaTextMenu,
                      controller: ctrl,
                      autofocus: true,
                      textInputAction: TextInputAction.done,
                      onSubmitted: (String v) =>
                          Navigator.of(context).pop(v.trim()),
                      style: TextStyle(
                        color: LunaBackdropStyle.glassForegroundOf(context),
                        fontSize: 14.5,
                      ),
                      decoration: InputDecoration(
                        border: InputBorder.none,
                        hintText: '例如 gpt-image-1 / gemini-2.5-flash-image',
                        hintStyle: TextStyle(
                          color: LunaBackdropStyle.glassForegroundOf(context)
                              .withAlpha(0xA8),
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
                          onTap: () => Navigator.of(context).pop(),
                          child: Container(
                            height: 40.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color: LunaBackdropStyle.glassForegroundOf(
                                context,
                              ).withAlpha(0x14),
                              borderRadius: BorderRadius.circular(20.0),
                            ),
                            child: Text(
                              '取消',
                              style: TextStyle(
                                color: LunaBackdropStyle.glassForegroundOf(
                                  context,
                                ).withAlpha(0xAA),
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
                              Navigator.of(context).pop(ctrl.text.trim()),
                          child: Container(
                            height: 40.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color: LunaBackdropStyle.glassForegroundOf(
                                context,
                              ).withAlpha(0x28),
                              borderRadius: BorderRadius.circular(20.0),
                            ),
                            child: Text(
                              '添加',
                              style: TextStyle(
                                color: LunaBackdropStyle.glassForegroundOf(
                                  context,
                                ),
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
    if (mounted && added != null && added.isNotEmpty) {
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

  Widget _buildDropletPanel(BuildContext context) {
    final isCatalog = renderedDropletMode == ModelDropletMode.catalog;
    return AnimatedBuilder(
      animation: dropletController,
      child: RepaintBoundary(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(14.0, 4.0, 14.0, 12.0),
          child: Container(
            decoration: BoxDecoration(
              color: LunaBackdropStyle.glassForegroundOf(context)
                  .withAlpha(0x14),
              borderRadius: BorderRadius.circular(18.0),
              border: Border.all(
                color: LunaBackdropStyle.glassForegroundOf(context)
                    .withAlpha(0x20),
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
                        Expanded(
                          child: Text(
                            '尚未拉取模型，可点击获取或手动添加',
                            style: TextStyle(
                              color: LunaBackdropStyle.glassForegroundOf(
                                context,
                              ).withAlpha(0x78),
                              fontSize: 13.0,
                            ),
                          ),
                        ),
                        GestureDetector(
                          onTap: () => _showAddManualModelDialog(context),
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
                      separatorBuilder: (_, _) => const LunaGlassCardDivider(),
                      itemBuilder: (BuildContext ctx, int idx) {
                        final ModelCatalogEntry entry = _models[idx];
                        final bool selected = entry.id == _primaryModel;
                        return InkWell(
                          onTap: () {
                            HapticFeedback.selectionClick();
                            setState(() => _primaryModel = entry.id);
                            closeDroplet();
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
                                          ? LunaBackdropStyle.glassForegroundOf(
                                              context,
                                            )
                                          : LunaBackdropStyle.glassForegroundOf(
                                              context,
                                            ).withAlpha(0xC2),
                                      fontSize: 14.0,
                                      fontWeight: selected
                                          ? FontWeight.w600
                                          : FontWeight.w400,
                                    ),
                                  ),
                                ),
                                if (selected)
                                  LunaGlyph.check(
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
                                    child: Padding(
                                      padding: EdgeInsets.only(left: 8.0),
                                      child: LunaGlyph.trash(
                                        size: 15.0,
                                        color:
                                            LunaBackdropStyle.glassForegroundOf(
                                              context,
                                            ).withAlpha(0x78),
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
                    onTap: () => _showAddManualModelDialog(context),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(vertical: 11.0),
                      child: Center(
                        child: Text(
                          '+ 手动添加模型',
                          style: TextStyle(
                            color: Color(
                              LunaRustBridge.appearanceConfig.value.accentColor,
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
      builder: (context, child) {
        final t = dropletController.value.clamp(0.0, 1.0);
        if (t <= .002) return const SizedBox.shrink();
        return ClipRect(
          child: Align(
            alignment: Alignment.topCenter,
            heightFactor: t,
            child: child,
          ),
        );
      },
    );
  }

  @override
  Widget build(BuildContext context) {
    final Color accent = Color(
      LunaRustBridge.appearanceConfig.value.accentColor,
    );
    final int rawProtoIdx = ImageModelConfigScreen.visibleProtocols.indexOf(
      _protocol,
    );
    final int selectedProtocolIdx = rawProtoIdx < 0 ? 0 : rawProtoIdx;
    final int selectedQualityIdx = ImageModelConfigScreen.qualities.indexOf(
      _quality,
    );

    return LunaSettingsPage(
      adaptiveGlass: true,
      screenKey: ImageModelConfigScreen.screenKey,
      controller: _scrollController,
      repaint: _pageTransformRepaint,
      bottomPadding: 36,
      isFastTransition: () => dropletController.isAnimating,
      header: LunaGlassPageHeader(
        title: '生图模型',
        backButtonKey: ImageModelConfigScreen.backButtonKey,
        backRimAngleRad: -0.28,
        onBack: () => Navigator.of(context).maybePop(),
        trailing: lunaSettingsSaveButton(
          key: ImageModelConfigScreen.saveButtonKey,
          semanticsLabel: '保存生图配置',
          onTap: _saveConfig,
        ),
      ),
      buildChildren: (context) => [
        LunaModelKeyIsland(
          scope: LunaModelKeyScope.image,
          cardId: _cardId,
          controller: _apiKeyController,
          fieldKey: ImageModelConfigScreen.apiKeyFieldKey,
          enabled: !_isSaving && !_isFetchingModels && !_isTestingConnection,
        ),
        const SizedBox(height: 14),

        // Card 1: Image API Protocol + Endpoint
        LiquidGlassCard(
          borderRadius: 26.0,
          rimIntensity: 0.62,
          frostStrength: 0.38,
          rimAngleRad: -0.34,
          rimSpread: -0.04,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Padding(
                padding: const EdgeInsets.fromLTRB(18.0, 16.0, 18.0, 14.0),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        LunaGlyph.protocol(
                          color: LunaBackdropStyle.glassForegroundOf(context),
                          size: 19.0,
                        ),
                        SizedBox(width: 12.0),
                        Text(
                          '生图协议',
                          style: TextStyle(
                            color: LunaBackdropStyle.glassForegroundOf(context),
                            fontSize: 15.5,
                            fontWeight: FontWeight.w500,
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 12.0),
                    LunaSlidingLiquidSegment(
                      labels: ImageModelConfigScreen.visibleProtocols
                          .map(LunaRustBridge.imageProtocolShortLabel)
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
                    LunaGlyph.globeLink(
                      color: LunaBackdropStyle.glassForegroundOf(context),
                      size: 19.0,
                    ),
                    const SizedBox(width: 12.0),
                    Text(
                      'API 地址',
                      style: TextStyle(
                        color: LunaBackdropStyle.glassForegroundOf(context),
                        fontSize: 15.0,
                        fontWeight: FontWeight.w500,
                      ),
                    ),
                    const SizedBox(width: 12.0),
                    Expanded(
                      child: TextField(
                        contextMenuBuilder: buildLunaTextMenu,
                        key: ImageModelConfigScreen.baseUrlFieldKey,
                        controller: _baseUrlController,
                        textAlign: TextAlign.right,
                        keyboardType: TextInputType.url,
                        style: TextStyle(
                          color: LunaBackdropStyle.glassForegroundOf(context)
                              .withAlpha(0xD8),
                          fontSize: 14.0,
                        ),
                        decoration: InputDecoration(
                          border: InputBorder.none,
                          hintText: 'https://api.openai.com/v1',
                          hintStyle: TextStyle(
                            color: LunaBackdropStyle.glassForegroundOf(context)
                                .withAlpha(0xA8),
                            fontSize: 13.5,
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
              LunaGlassReveal(
                child: _endpointCheck.isValid
                    ? null
                    : Padding(
                        padding: const EdgeInsets.fromLTRB(
                          18.0,
                          0.0,
                          18.0,
                          10.0,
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
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              LunaSettingsRow(
                rowKey: ImageModelConfigScreen.primaryModelRowKey,
                icon: (color) =>
                    LunaGlyph.sparkleStar(size: 19.5, color: color),
                title: '选择生图模型',
                trailingText: _primaryModel.isEmpty ? '未选择' : _primaryModel,
                highlightValue: _primaryModel.isNotEmpty,
                verticalPadding: 16,
                chevronProgress:
                    renderedDropletMode == ModelDropletMode.pickPrimary
                    ? dropletController
                    : null,
                onTap: () => toggleDroplet(ModelDropletMode.pickPrimary),
              ),
              if (renderedDropletMode == ModelDropletMode.pickPrimary)
                _buildDropletPanel(context),
              const LunaGlassCardDivider(),
              LunaSettingsRow(
                rowKey: ImageModelConfigScreen.modelCatalogRowKey,
                icon: (color) => LunaGlyph.catalog(size: 19, color: color),
                title: '模型目录',
                trailingText: '${_models.length}',
                verticalPadding: 16,
                chevronProgress: renderedDropletMode == ModelDropletMode.catalog
                    ? dropletController
                    : null,
                onTap: () => toggleDroplet(ModelDropletMode.catalog),
              ),
              if (renderedDropletMode == ModelDropletMode.catalog)
                _buildDropletPanel(context),
              const LunaGlassCardDivider(),
              Padding(
                padding: const EdgeInsets.fromLTRB(18.0, 15.0, 18.0, 16.0),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        LunaGlyph.photo(
                          color: LunaBackdropStyle.glassForegroundOf(context),
                          size: 19.0,
                        ),
                        const SizedBox(width: 12.0),
                        Text(
                          '生图质量',
                          style: TextStyle(
                            color: LunaBackdropStyle.glassForegroundOf(context),
                            fontSize: 15.5,
                            fontWeight: FontWeight.w500,
                          ),
                        ),
                        const Spacer(),
                        Text(
                          LunaRustBridge.imageQualityLabel(_quality),
                          style: TextStyle(
                            color: LunaBackdropStyle.glassForegroundOf(context),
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
                          () =>
                              _quality = ImageModelConfigScreen.qualities[idx],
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
                            angle: _spinController.value * math.pi * 2.0,
                            child: child,
                          );
                        },
                        child: LunaGlyph.refresh(
                          size: 18.0,
                          color: LunaBackdropStyle.glassForegroundOf(context),
                        ),
                      ),
                      const SizedBox(width: 9.0),
                      Text(
                        _isFetchingModels ? '获取中…' : '获取模型',
                        style: TextStyle(
                          color: LunaBackdropStyle.glassForegroundOf(context),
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
                  key: ImageModelConfigScreen.testConnectionButtonKey,
                  height: 52.0,
                  child: Row(
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: <Widget>[
                      LunaGlyph.pulseBolt(
                        size: 18.0,
                        color: LunaBackdropStyle.glassForegroundOf(context),
                      ),
                      const SizedBox(width: 9.0),
                      Text(
                        _isTestingConnection ? '测试中…' : '测试连接',
                        style: TextStyle(
                          color: LunaBackdropStyle.glassForegroundOf(context),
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
    );
  }
}
