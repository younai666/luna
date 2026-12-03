import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/widgets/luna_text_menu.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';

/// Fullscreen OLED Liquid Glass `沉浸模式` page (inspired by AAswordman/Operit
/// Waifu Mode), bound per active character card and persisted in Rust.
class ImmersiveModeScreen extends StatefulWidget {
  const ImmersiveModeScreen({super.key});

  static const Key screenKey = Key('luna_immersive_screen');
  static const Key backButtonKey = Key('luna_immersive_back');
  static const Key enableSwitchKey = Key('luna_immersive_enable');
  static const Key mergeSendSwitchKey = Key('luna_immersive_merge_send');
  static const Key removePunctSwitchKey = Key('luna_immersive_remove_punct');
  static const Key customPromptFieldKey = Key('luna_immersive_custom_prompt');

  @override
  State<ImmersiveModeScreen> createState() => _ImmersiveModeScreenState();
}

class _ImmersiveModeScreenState extends State<ImmersiveModeScreen> {
  final ScrollController _scrollController = ScrollController();
  late final TextEditingController _promptController;

  @override
  void initState() {
    super.initState();
    _promptController = TextEditingController(
      text: LunaRustBridge.immersiveConfig.value.customPrompt,
    );
  }

  @override
  void dispose() {
    dismissLunaToast();
    _scrollController.dispose();
    _promptController.dispose();
    super.dispose();
  }

  Future<void> _update(ImmersiveModeConfigDto next) async {
    await LunaRustBridge.updateImmersiveConfig(next);
  }

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safe = MediaQuery.paddingOf(context);
    final double headerClearance = safe.top + 82.0;

    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (BuildContext context, AppearanceConfigDto appearance, _) {
        final Color accent = Color(appearance.accentColor);
        return ValueListenableBuilder<ImmersiveModeConfigDto>(
          valueListenable: LunaRustBridge.immersiveConfig,
          builder: (BuildContext context, ImmersiveModeConfigDto cfg, _) {
            final int charDelayMs = cfg.charDelayMs > 0
                ? cfg.charDelayMs
                : LunaRustBridge.defaultImmersiveCharDelayMs;
            final double charsPerSec = 1000.0 / charDelayMs;
            return Scaffold(
              key: ImmersiveModeScreen.screenKey,
              backgroundColor: LunaColors.pureBlack,
              body: LunaPageBackdrop(
                isChat: false,
                child: Stack(
                  children: <Widget>[
                    Positioned.fill(
                      child: LiquidGlassTransformScope(
                        repaint: _scrollController,
                        child: GestureDetector(
                          behavior: HitTestBehavior.translucent,
                          onTap: () =>
                              FocusManager.instance.primaryFocus?.unfocus(),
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
                              // Bound Character Card badge
                              LiquidGlassCard(
                                borderRadius: 24.0,
                                rimIntensity: 0.60,
                                frostStrength: 0.38,
                                rimAngleRad: -0.34,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 18.0,
                                  vertical: 14.0,
                                ),
                                child: Row(
                                  children: <Widget>[
                                    const LunaGlyph.persona(size: 19.0),
                                    const SizedBox(width: 12.0),
                                    const Text(
                                      '绑定角色卡',
                                      style: TextStyle(
                                        color: Color(0x99FFFFFF),
                                        fontSize: 13.5,
                                        fontWeight: FontWeight.w500,
                                      ),
                                    ),
                                    const Spacer(),
                                    Text(
                                      cfg.boundCardName,
                                      style: const TextStyle(
                                        color: LunaColors.pureWhite,
                                        fontSize: 15.0,
                                        fontWeight: FontWeight.w700,
                                      ),
                                    ),
                                  ],
                                ),
                              ),

                              const SizedBox(height: 16.0),

                              // Master toggle + Remove punctuation
                              LiquidGlassCard(
                                borderRadius: 26.0,
                                rimIntensity: 0.60,
                                frostStrength: 0.38,
                                rimAngleRad: 0.48,
                                child: Column(
                                  children: <Widget>[
                                    _ImmersiveToggleRow(
                                      switchKey:
                                          ImmersiveModeScreen.enableSwitchKey,
                                      icon: const LunaGlyph.immersiveHeart(
                                        size: 19.5,
                                      ),
                                      title: '启用沉浸模式',
                                      subtitle: 'AI 回复按标点分割逐句发送',
                                      value: cfg.enabled,
                                      accent: accent,
                                      onChanged: (bool v) {
                                        HapticFeedback.selectionClick();
                                        _update(
                                          ImmersiveModeConfigDto(
                                            enabled: v,
                                            boundCardId: cfg.boundCardId,
                                            boundCardName: cfg.boundCardName,
                                            mergeSendEnabled:
                                                cfg.mergeSendEnabled,
                                            mergeSendDelayMs:
                                                cfg.mergeSendDelayMs,
                                            charDelayMs: cfg.charDelayMs,
                                            removePunctuation:
                                                cfg.removePunctuation,
                                            customPrompt: cfg.customPrompt,
                                          ),
                                        );
                                      },
                                    ),
                                    const LunaGlassCardDivider(indent: 52.0),
                                    _ImmersiveToggleRow(
                                      switchKey: ImmersiveModeScreen
                                          .removePunctSwitchKey,
                                      icon: const LunaGlyph.bubble(size: 19.0),
                                      title: '去除句末标点',
                                      subtitle: '分段时隐藏句尾句号与叹号，保留省略号',
                                      value: cfg.removePunctuation,
                                      accent: accent,
                                      onChanged: (bool v) {
                                        HapticFeedback.selectionClick();
                                        _update(
                                          ImmersiveModeConfigDto(
                                            enabled: cfg.enabled,
                                            boundCardId: cfg.boundCardId,
                                            boundCardName: cfg.boundCardName,
                                            mergeSendEnabled:
                                                cfg.mergeSendEnabled,
                                            mergeSendDelayMs:
                                                cfg.mergeSendDelayMs,
                                            charDelayMs: cfg.charDelayMs,
                                            removePunctuation: v,
                                            customPrompt: cfg.customPrompt,
                                          ),
                                        );
                                      },
                                    ),
                                  ],
                                ),
                              ),

                              const SizedBox(height: 16.0),

                              // Merge send + Merge delay slider
                              LiquidGlassCard(
                                borderRadius: 26.0,
                                rimIntensity: 0.60,
                                frostStrength: 0.38,
                                rimAngleRad: -0.76,
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: <Widget>[
                                    _ImmersiveToggleRow(
                                      switchKey: ImmersiveModeScreen
                                          .mergeSendSwitchKey,
                                      icon: const LunaGlyph.protocol(size: 19.0),
                                      title: '合并发送',
                                      subtitle: '连发多条短消息时停顿后合并给 AI',
                                      value: cfg.mergeSendEnabled,
                                      accent: accent,
                                      onChanged: (bool v) {
                                        HapticFeedback.selectionClick();
                                        _update(
                                          ImmersiveModeConfigDto(
                                            enabled: cfg.enabled,
                                            boundCardId: cfg.boundCardId,
                                            boundCardName: cfg.boundCardName,
                                            mergeSendEnabled: v,
                                            mergeSendDelayMs:
                                                cfg.mergeSendDelayMs,
                                            charDelayMs: cfg.charDelayMs,
                                            removePunctuation:
                                                cfg.removePunctuation,
                                            customPrompt: cfg.customPrompt,
                                          ),
                                        );
                                      },
                                    ),
                                    const LunaGlassCardDivider(indent: 52.0),
                                    Padding(
                                      padding: const EdgeInsets.fromLTRB(
                                        18.0,
                                        14.0,
                                        18.0,
                                        14.0,
                                      ),
                                      child: Column(
                                        crossAxisAlignment:
                                            CrossAxisAlignment.start,
                                        children: <Widget>[
                                          Row(
                                            children: <Widget>[
                                              const Text(
                                                '合并发送间隔',
                                                style: TextStyle(
                                                  color: LunaColors.pureWhite,
                                                  fontSize: 14.5,
                                                  fontWeight: FontWeight.w600,
                                                ),
                                              ),
                                              const Spacer(),
                                              Text(
                                                '${cfg.mergeSendDelayMs} ms',
                                                style: const TextStyle(
                                                  color: LunaColors.primaryText,
                                                  fontSize: 13.0,
                                                  fontWeight: FontWeight.w700,
                                                ),
                                              ),
                                            ],
                                          ),
                                          const SizedBox(height: 8.0),
                                          SliderTheme(
                                            data: _sliderTheme(accent),
                                            child: Slider(
                                              value: cfg.mergeSendDelayMs
                                                  .toDouble()
                                                  .clamp(500.0, 10000.0),
                                              min: 500.0,
                                              max: 10000.0,
                                              divisions: 19,
                                              onChanged: (double val) {
                                                _update(
                                                  ImmersiveModeConfigDto(
                                                    enabled: cfg.enabled,
                                                    boundCardId:
                                                        cfg.boundCardId,
                                                    boundCardName:
                                                        cfg.boundCardName,
                                                    mergeSendEnabled:
                                                        cfg.mergeSendEnabled,
                                                    mergeSendDelayMs: val
                                                        .round(),
                                                    charDelayMs:
                                                        cfg.charDelayMs,
                                                    removePunctuation:
                                                        cfg.removePunctuation,
                                                    customPrompt:
                                                        cfg.customPrompt,
                                                  ),
                                                );
                                              },
                                            ),
                                          ),
                                        ],
                                      ),
                                    ),
                                  ],
                                ),
                              ),

                              const SizedBox(height: 16.0),

                              // Typing speed settings (ms/char + chars/sec)
                              LiquidGlassCard(
                                borderRadius: 26.0,
                                rimIntensity: 0.60,
                                frostStrength: 0.38,
                                rimAngleRad: 0.86,
                                padding: const EdgeInsets.fromLTRB(
                                  18.0,
                                  16.0,
                                  18.0,
                                  14.0,
                                ),
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: <Widget>[
                                    Row(
                                      children: <Widget>[
                                        const LunaGlyph.context(size: 19.0),
                                        const SizedBox(width: 11.0),
                                        const Text(
                                          '打字速度设置',
                                          style: TextStyle(
                                            color: LunaColors.pureWhite,
                                            fontSize: 15.0,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                        const Spacer(),
                                        Text(
                                          '每秒 ${charsPerSec.toStringAsFixed(1)} 字',
                                          style: const TextStyle(
                                            color: LunaColors.primaryText,
                                            fontSize: 13.0,
                                            fontWeight: FontWeight.w700,
                                          ),
                                        ),
                                      ],
                                    ),
                                    const SizedBox(height: 8.0),
                                    Row(
                                      children: <Widget>[
                                        const Text(
                                          '快',
                                          style: TextStyle(
                                            color: Color(0x88FFFFFF),
                                            fontSize: 12.0,
                                          ),
                                        ),
                                        Expanded(
                                          child: SliderTheme(
                                            data: _sliderTheme(accent),
                                            child: Slider(
                                              value: charDelayMs
                                                  .toDouble()
                                                  .clamp(50.0, 800.0),
                                              min: 50.0,
                                              max: 800.0,
                                              divisions: 30,
                                              onChanged: (double val) {
                                                _update(
                                                  ImmersiveModeConfigDto(
                                                    enabled: cfg.enabled,
                                                    boundCardId:
                                                        cfg.boundCardId,
                                                    boundCardName:
                                                        cfg.boundCardName,
                                                    mergeSendEnabled:
                                                        cfg.mergeSendEnabled,
                                                    mergeSendDelayMs:
                                                        cfg.mergeSendDelayMs,
                                                    charDelayMs: val.round(),
                                                    removePunctuation:
                                                        cfg.removePunctuation,
                                                    customPrompt:
                                                        cfg.customPrompt,
                                                  ),
                                                );
                                              },
                                            ),
                                          ),
                                        ),
                                        const Text(
                                          '慢',
                                          style: TextStyle(
                                            color: Color(0x88FFFFFF),
                                            fontSize: 12.0,
                                          ),
                                        ),
                                      ],
                                    ),
                                  ],
                                ),
                              ),

                              const SizedBox(height: 16.0),

                              // Immersive custom dialogue rule prompt
                              LiquidGlassCard(
                                borderRadius: 26.0,
                                rimIntensity: 0.60,
                                frostStrength: 0.38,
                                rimAngleRad: -0.45,
                                padding: const EdgeInsets.fromLTRB(
                                  18.0,
                                  16.0,
                                  18.0,
                                  16.0,
                                ),
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: <Widget>[
                                    const Row(
                                      children: <Widget>[
                                        LunaGlyph.newChat(size: 18.5),
                                        SizedBox(width: 11.0),
                                        Text(
                                          '沉浸对话提示词',
                                          style: TextStyle(
                                            color: LunaColors.pureWhite,
                                            fontSize: 15.0,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                      ],
                                    ),
                                    const SizedBox(height: 11.0),
                                    TextField(
                                      contextMenuBuilder: buildLunaTextMenu,
                                      key: ImmersiveModeScreen
                                          .customPromptFieldKey,
                                      controller: _promptController,
                                      minLines: 3,
                                      maxLines: 6,
                                      keyboardType: TextInputType.multiline,
                                      onChanged: (String text) {
                                        _update(
                                          ImmersiveModeConfigDto(
                                            enabled: cfg.enabled,
                                            boundCardId: cfg.boundCardId,
                                            boundCardName: cfg.boundCardName,
                                            mergeSendEnabled:
                                                cfg.mergeSendEnabled,
                                            mergeSendDelayMs:
                                                cfg.mergeSendDelayMs,
                                            charDelayMs: cfg.charDelayMs,
                                            removePunctuation:
                                                cfg.removePunctuation,
                                            customPrompt: text,
                                          ),
                                        );
                                      },
                                      style: const TextStyle(
                                        color: LunaColors.primaryText,
                                        fontSize: 14.0,
                                        height: 1.48,
                                      ),
                                      decoration: const InputDecoration(
                                        isDense: true,
                                        border: InputBorder.none,
                                        contentPadding: EdgeInsets.zero,
                                        hintText: '开启沉浸模式时自动附加给 AI 的聊天规范…',
                                        hintStyle: TextStyle(
                                          color: Color(0x4AFFFFFF),
                                          fontSize: 13.5,
                                        ),
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),

                    Positioned(
                      left: 0.0,
                      right: 0.0,
                      top: 0.0,
                      child: LunaGlassPageHeader(
                        title: '沉浸模式',
                        backButtonKey: ImmersiveModeScreen.backButtonKey,
                        backRimAngleRad: -0.30,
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

  SliderThemeData _sliderTheme(Color accent) {
    return SliderThemeData(
      activeTrackColor: accent,
      inactiveTrackColor: const Color(0x26FFFFFF),
      thumbColor: LunaColors.pureWhite,
      overlayColor: accent.withAlpha(0x30),
      trackHeight: 4.0,
      thumbShape: const RoundSliderThumbShape(enabledThumbRadius: 8.5),
    );
  }
}

class _ImmersiveToggleRow extends StatelessWidget {
  const _ImmersiveToggleRow({
    this.switchKey,
    required this.icon,
    required this.title,
    required this.subtitle,
    required this.value,
    required this.accent,
    required this.onChanged,
  });

  final Key? switchKey;
  final Widget icon;
  final String title;
  final String subtitle;
  final bool value;
  final Color accent;
  final ValueChanged<bool> onChanged;

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      key: switchKey,
      behavior: HitTestBehavior.opaque,
      onTap: () => onChanged(!value),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(18.0, 15.0, 16.0, 15.0),
        child: Row(
          children: <Widget>[
            SizedBox(width: 22.0, child: Center(child: icon)),
            const SizedBox(width: 13.0),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(
                    title,
                    style: const TextStyle(
                      color: LunaColors.pureWhite,
                      fontSize: 15.0,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                  const SizedBox(height: 2.5),
                  Text(
                    subtitle,
                    style: const TextStyle(
                      color: Color(0x78FFFFFF),
                      fontSize: 12.2,
                    ),
                  ),
                ],
              ),
            ),
            const SizedBox(width: 12.0),
            _PlumpGlassSwitch(value: value, accent: accent),
          ],
        ),
      ),
    );
  }
}

class _PlumpGlassSwitch extends StatefulWidget {
  const _PlumpGlassSwitch({required this.value, required this.accent});

  final bool value;
  final Color accent;

  @override
  State<_PlumpGlassSwitch> createState() => _PlumpGlassSwitchState();
}

class _PlumpGlassSwitchState extends State<_PlumpGlassSwitch>
    with SingleTickerProviderStateMixin {
  late final AnimationController _stretchCtrl;

  @override
  void initState() {
    super.initState();
    _stretchCtrl = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 260),
    );
  }

  @override
  void didUpdateWidget(covariant _PlumpGlassSwitch oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.value != widget.value) {
      _stretchCtrl.forward(from: 0.0);
    }
  }

  @override
  void dispose() {
    _stretchCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedContainer(
      duration: const Duration(milliseconds: 260),
      curve: const Cubic(0.20, 0.96, 0.30, 1.0),
      width: 50.0,
      height: 28.0,
      padding: const EdgeInsets.all(3.0),
      decoration: BoxDecoration(
        color: widget.value ? widget.accent : const Color(0x26FFFFFF),
        borderRadius: BorderRadius.circular(14.0),
      ),
      child: AnimatedAlign(
        duration: const Duration(milliseconds: 260),
        curve: const Cubic(0.18, 1.04, 0.28, 1.0),
        alignment: widget.value ? Alignment.centerRight : Alignment.centerLeft,
        child: AnimatedBuilder(
          animation: _stretchCtrl,
          builder: (BuildContext context, _) {
            final double p = _stretchCtrl.value;
            final double stretch = (1.0 - (2.0 * p - 1.0).abs()).clamp(
              0.0,
              1.0,
            );
            return Container(
              width: 22.0 + 5.5 * stretch,
              height: 22.0 - 1.2 * stretch,
              decoration: BoxDecoration(
                borderRadius: BorderRadius.circular(11.0),
                color: LunaColors.pureWhite,
              ),
            );
          },
        ),
      ),
    );
  }
}
