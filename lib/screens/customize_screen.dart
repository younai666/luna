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

part 'customize/text_model_config_screen.dart';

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

