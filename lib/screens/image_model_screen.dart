import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/model_config_controls.dart';
import 'package:luna/widgets/luna_text_menu.dart';
import 'package:luna/services/luna_model_keys.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_model_key_island.dart';
import 'package:luna/widgets/luna_surface.dart';

/// Per-character image generation model configuration.
class ImageModelConfigScreen extends StatefulWidget {
  const ImageModelConfigScreen({super.key, this.cardId});

  final String? cardId;

  static const Key screenKey = Key('luna_image_model_screen');
  static const Key backButtonKey = Key('luna_image_model_back');
  static const Key saveButtonKey = Key('luna_image_model_save');
  static const Key baseUrlFieldKey = Key('luna_image_model_base_url');
  static const Key apiKeyFieldKey = Key('luna_image_model_api_key');
  static const Key primaryModelRowKey = Key('luna_image_model_primary');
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
    with TickerProviderStateMixin, ModelPickerState<ImageModelConfigScreen> {
  final ScrollController _scrollController = ScrollController();
  late final _cardId = widget.cardId ?? LunaRustBridge.activeCharacterCard.id;
  late final TextEditingController _baseUrlController;
  late final TextEditingController _apiKeyController;
  late final Listenable _pageTransformRepaint;

  late ImageApiProtocol _protocol;
  late String _primaryModel;
  late List<ModelCatalogEntry> _models;
  late ImageQuality _quality;
  bool _isSaving = false;
  bool _isFetchingModels = false;
  bool _isTestingConnection = false;

  late EndpointValidationDto _endpointCheck;
  final _draftKey = DraftEndpointKeyBinding();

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

    _pageTransformRepaint = Listenable.merge(<Listenable>[
      _scrollController,
      modelPickerMotion,
    ]);
  }

  @override
  void dispose() {
    _baseUrlController.removeListener(_handleBaseUrlChanged);
    _baseUrlController.dispose();
    _apiKeyController.dispose();
    _scrollController.dispose();
    super.dispose();
  }

  EndpointValidationDto _validateBaseUrl() => validateModelEndpoint(
    _protocol,
    _baseUrlController,
    LunaRustBridge.validateImageEndpoint,
  );

  void _handleBaseUrlChanged() {
    final next = _validateBaseUrl();
    _draftKey.retainIfSameOrigin(next);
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
    if (_isSaving || _isFetchingModels || _isTestingConnection) return;
    if (!confirmModelEndpoint(context, _endpointCheck)) return;
    // Removing an existing selection must still let users disable generation.
    if (_primaryModel.isEmpty &&
        LunaRustBridge.imageModelFor(_cardId).value.primaryModel.isEmpty) {
      setModelPickerOpen(true);
      showLunaToast(context, '请选择生图模型');
      return;
    }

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
      _draftKey.clear();
      setState(() {
        _baseUrlController.text = saved.baseUrl;
        _primaryModel = saved.primaryModel;
        _models = List<ModelCatalogEntry>.from(saved.models);
        _quality = saved.quality;
      });
      HapticFeedback.lightImpact();
      showLunaToast(context, saved.primaryModel.isEmpty ? '已停用生图' : '已保存生图配置');
    } catch (error) {
      if (mounted) {
        showLunaToast(context, '保存失败：$error', isError: true);
      }
    } finally {
      if (mounted) setState(() => _isSaving = false);
    }
  }

  Future<({bool ok, String? overrideKey})> _resolveImageOverrideKey(
    EndpointValidationDto check,
  ) async {
    final enteredKey = _apiKeyController.text.trim();
    if (enteredKey.isNotEmpty) return (ok: true, overrideKey: enteredKey);
    final saved = LunaRustBridge.imageModelFor(_cardId).value;
    if (DraftEndpointKeyBinding.originOfUrl(saved.baseUrl) ==
        DraftEndpointKeyBinding.originOf(check)) {
      return (ok: true, overrideKey: null);
    }
    final slot = _draftKey.authorizedSlotFor(check);
    if (slot == null) return (ok: true, overrideKey: null);
    try {
      final secret = await LunaRustBridge.resolveModelKeyOverride(
        LunaModelKeyScope.image,
        _cardId,
        slot,
      );
      return (ok: true, overrideKey: secret);
    } catch (_) {
      if (mounted) {
        showLunaToast(context, '无法读取已保存密钥', isError: true);
      }
      return (ok: false, overrideKey: null);
    }
  }

  Future<void> _fetchModels() async {
    FocusManager.instance.primaryFocus?.unfocus();
    if (_isFetchingModels) return;
    if (!confirmModelEndpoint(context, _endpointCheck)) return;

    final protocol = _protocol;
    final check = _endpointCheck;
    final baseUrl = check.normalizedBaseUrl;
    setState(() => _isFetchingModels = true);
    try {
      final keyResult = await _resolveImageOverrideKey(check);
      if (!keyResult.ok ||
          !mounted ||
          _protocol != protocol ||
          _endpointCheck.normalizedBaseUrl != baseUrl) {
        return;
      }
      final FetchModelsResultDto res =
          await LunaRustBridge.fetchImageModelsList(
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
      if (res.ok) {
        final merged = mergeModelCatalog(
          _models,
          res.models,
          preferManual: true,
        );
        setState(() => _models = merged);
        if (_primaryModel.isEmpty && merged.isNotEmpty) {
          setModelPickerOpen(true);
        }
        HapticFeedback.lightImpact();
        showLunaToast(context, '已获取 ${res.models.length} 个模型');
      } else {
        showLunaToast(context, res.message, isError: true);
      }
    } finally {
      if (mounted) {
        setState(() => _isFetchingModels = false);
      }
    }
  }

  Future<void> _testConnection() async {
    FocusManager.instance.primaryFocus?.unfocus();
    if (_isTestingConnection) return;
    if (!confirmModelEndpoint(context, _endpointCheck)) return;

    final protocol = _protocol;
    final check = _endpointCheck;
    final baseUrl = check.normalizedBaseUrl;
    setState(() => _isTestingConnection = true);
    try {
      final keyResult = await _resolveImageOverrideKey(check);
      if (!keyResult.ok ||
          !mounted ||
          _protocol != protocol ||
          _endpointCheck.normalizedBaseUrl != baseUrl) {
        return;
      }
      final ConnectionTestResultDto res =
          await LunaRustBridge.testImageConnection(
            cardId: _cardId,
            protocol: protocol,
            baseUrl: baseUrl,
            modelId: _primaryModel,
            apiKeyOverride: keyResult.overrideKey,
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
        final bool isStandard =
            LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
        final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
        final Color ink = LunaBackdropStyle.glassForegroundOf(context);
        final Color accent = isStandard
            ? scheme.primary
            : Theme.of(context).colorScheme.primary;
        final Color fieldFill = isStandard
            ? (scheme.brightness == Brightness.dark
                  ? scheme.surfaceContainerHighest
                  : scheme.surfaceContainerHigh)
            : ink.withAlpha(0x14);
        final OutlineInputBorder idleBorder = OutlineInputBorder(
          borderRadius: BorderRadius.circular(prism.AppCorner.lg),
          borderSide: isStandard
              ? BorderSide(
                  color: scheme.outlineVariant.withValues(alpha: 0.45),
                  width: 0.8,
                )
              : BorderSide.none,
        );
        final OutlineInputBorder focusedBorder = OutlineInputBorder(
          borderRadius: BorderRadius.circular(prism.AppCorner.lg),
          borderSide: BorderSide(color: accent, width: 1.4),
        );
        final Widget content = Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Text(
              '手动添加生图模型',
              style: TextStyle(
                color: ink,
                fontSize: 17.0,
                fontWeight: FontWeight.w700,
              ),
            ),
            const SizedBox(height: 12.0),
            TextField(
              contextMenuBuilder: buildLunaTextMenu,
              controller: ctrl,
              autofocus: true,
              cursorColor: accent,
              textInputAction: TextInputAction.done,
              onSubmitted: (String v) => Navigator.of(context).pop(v.trim()),
              style: TextStyle(color: ink, fontSize: 14.5),
              decoration: InputDecoration(
                isDense: true,
                filled: true,
                fillColor: fieldFill,
                contentPadding: const EdgeInsets.symmetric(
                  horizontal: 14.0,
                  vertical: 12.0,
                ),
                border: idleBorder,
                enabledBorder: idleBorder,
                focusedBorder: focusedBorder,
                hintText: '模型 ID',
                hintStyle: TextStyle(
                  color: isStandard
                      ? scheme.onSurfaceVariant
                      : ink.withAlpha(0xA8),
                  fontSize: 13.5,
                ),
              ),
            ),
            const SizedBox(height: 16.0),
            Row(
              children: <Widget>[
                Expanded(
                  child: prism.PressSurface(
                    fill: isStandard
                        ? (scheme.brightness == Brightness.dark
                              ? scheme.surfaceContainerHighest
                              : scheme.surfaceContainerHigh)
                        : ink.withAlpha(0x14),
                    shape: prism.AppShape.full,
                    onPressed: () {
                      HapticFeedback.selectionClick();
                      Navigator.of(context).pop();
                    },
                    child: SizedBox(
                      height: 42.0,
                      child: Center(
                        child: Text(
                          '取消',
                          style: TextStyle(
                            color: isStandard
                                ? scheme.onSurface
                                : ink.withAlpha(0xAA),
                            fontSize: 14.0,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 10.0),
                Expanded(
                  child: prism.PressSurface(
                    fill: isStandard ? accent : ink.withAlpha(0x28),
                    shape: prism.AppShape.full,
                    onPressed: () {
                      HapticFeedback.selectionClick();
                      Navigator.of(context).pop(ctrl.text.trim());
                    },
                    child: SizedBox(
                      height: 42.0,
                      child: Center(
                        child: Text(
                          '添加',
                          style: TextStyle(
                            color: isStandard ? scheme.onPrimary : ink,
                            fontSize: 14.0,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ],
        );
        return Center(
          child: Dialog(
            backgroundColor: Colors.transparent,
            insetPadding: const EdgeInsets.symmetric(horizontal: 26.0),
            child: isStandard
                ? LunaSurface(
                    level: prism.SurfaceLevel.floatingOf(scheme),
                    borderRadius: prism.AppCorner.xxl,
                    borderSide: LunaSurface.floatingBorderSideOf(
                      context,
                      alwaysOnPureBlack: true,
                    ),
                    shadows: LunaSurface.floatingShadowsOf(
                      context,
                      prominent: true,
                    ),
                    padding: const EdgeInsets.fromLTRB(20.0, 20.0, 20.0, 16.0),
                    child: content,
                  )
                : LiquidGlassCard(
                    overlayStyle: LiquidGlassOverlayStyle.frosted,
                    borderRadius: 26.0,
                    rimIntensity: 0.62,
                    frostStrength: 0.42,
                    padding: const EdgeInsets.fromLTRB(20.0, 20.0, 20.0, 16.0),
                    child: content,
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

  void _selectModel(String modelId) {
    HapticFeedback.selectionClick();
    setState(() => _primaryModel = modelId);
    setModelPickerOpen(false);
  }

  void _deleteModel(String modelId) {
    HapticFeedback.selectionClick();
    setState(() {
      _models.removeWhere((model) => model.id == modelId);
      if (_primaryModel == modelId) _primaryModel = '';
    });
  }

  @override
  Widget build(BuildContext context) {
    final accent = Theme.of(context).colorScheme.primary;
    final busy = _isSaving || _isFetchingModels || _isTestingConnection;
    final int rawProtoIdx = ImageModelConfigScreen.visibleProtocols.indexOf(
      _protocol,
    );
    final int selectedProtocolIdx = rawProtoIdx < 0 ? 0 : rawProtoIdx;
    final int selectedQualityIdx = ImageModelConfigScreen.qualities.indexOf(
      _quality,
    );

    return PopScope<Object?>(
      canPop: !isModelPickerOpen,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) setModelPickerOpen(false);
      },
      child: LunaSettingsPage(
        adaptiveGlass: true,
        screenKey: ImageModelConfigScreen.screenKey,
        controller: _scrollController,
        repaint: _pageTransformRepaint,
        bottomPadding: 36,
        isFastTransition: () => modelPickerMotion.isAnimating,
        onBackgroundTap: () {
          FocusManager.instance.primaryFocus?.unfocus();
          setModelPickerOpen(false);
        },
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
            onKeySelected: (slot) => _draftKey.authorize(slot, _endpointCheck),
          ),
          const SizedBox(height: 14),

          // Card 1: Image API Protocol + Endpoint
          LunaSurface(
            borderRadius: prism.AppCorner.xl,
            rimIntensity: 0.62,
            frostStrength: 0.38,
            rimAngleRad: -0.34,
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
                              color: LunaBackdropStyle.glassForegroundOf(
                                context,
                              ),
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
                              color: LunaBackdropStyle.glassForegroundOf(
                                context,
                              ).withAlpha(0xA8),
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

          LunaSurface(
            borderRadius: prism.AppCorner.xl,
            rimIntensity: 0.60,
            frostStrength: 0.36,
            rimAngleRad: 0.28,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                LunaModelPicker(
                  rowKey: ImageModelConfigScreen.primaryModelRowKey,
                  motion: modelPickerMotion,
                  expanded: isModelPickerOpen,
                  primaryModel: _primaryModel,
                  models: _models,
                  accent: accent,
                  onToggle: toggleModelPicker,
                  onSelect: busy ? null : _selectModel,
                  onDelete: busy ? null : _deleteModel,
                  onFetch: busy ? null : _fetchModels,
                  onAdd: busy ? null : () => _showAddManualModelDialog(context),
                ),
                const LunaGlassCardDivider(indent: 50),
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
                              color: LunaBackdropStyle.glassForegroundOf(
                                context,
                              ),
                              fontSize: 15.5,
                              fontWeight: FontWeight.w500,
                            ),
                          ),
                          const Spacer(),
                          Text(
                            LunaRustBridge.imageQualityLabel(_quality),
                            style: TextStyle(
                              color: LunaBackdropStyle.glassForegroundOf(
                                context,
                              ),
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

          LunaModelNetworkActions(
            fetchKey: ImageModelConfigScreen.fetchModelsButtonKey,
            testKey: ImageModelConfigScreen.testConnectionButtonKey,
            fetching: _isFetchingModels,
            testing: _isTestingConnection,
            onFetch: busy ? null : _fetchModels,
            onTest: busy ? null : _testConnection,
          ),
        ],
      ),
    );
  }
}
