import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_secure_vault.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';

@immutable
class _PalettePreset {
  const _PalettePreset({
    required this.id,
    required this.name,
    required this.accent,
    required this.chatBg,
    required this.settingsBg,
    required this.userBubble,
    required this.aiBubble,
  });

  final String id;
  final String name;
  final int accent;
  final int chatBg;
  final int settingsBg;
  final int userBubble;
  final int aiBubble;
}

const int _sapphireBackground = 0xFF070F1E;
const int _amethystBackground = 0xFF110C20;
const int _roseBackground = 0xFF170D18;

const int _rubyUserBubble = 0xFF793043;
const int _sapphireUserBubble = 0xFF22518D;
const int _amethystUserBubble = 0xFF57388B;
const int _ioliteUserBubble = 0xFF3B506E;

const int _sapphireAiBubble = 0xFF263B5A;
const int _amethystAiBubble = 0xFF3A3058;
const int _roseAiBubble = 0xFF49324D;

const List<_PalettePreset> _kPresets = <_PalettePreset>[
  _PalettePreset(
    id: 'oled_sakura',
    name: '纯黑樱花',
    accent: 0xFFF973A8,
    chatBg: 0xFF000000,
    settingsBg: 0xFF000000,
    userBubble: LunaColors.defaultUserBubbleArgb,
    aiBubble: LunaColors.defaultAiBubbleArgb,
  ),
  _PalettePreset(
    id: 'graphite_silver',
    name: '曜石银灰',
    accent: 0xFFFFFFFF,
    chatBg: 0xFF000000,
    settingsBg: 0xFF000000,
    userBubble: _ioliteUserBubble,
    aiBubble: LunaColors.defaultAiBubbleArgb,
  ),
  _PalettePreset(
    id: 'midnight_ocean',
    name: '极夜海雾',
    accent: 0xFF5BB8FF,
    chatBg: _sapphireBackground,
    settingsBg: _sapphireBackground,
    userBubble: _sapphireUserBubble,
    aiBubble: _sapphireAiBubble,
  ),
  _PalettePreset(
    id: 'violet_dusk',
    name: '微光薰衣草',
    accent: 0xFFB388FF,
    chatBg: _amethystBackground,
    settingsBg: _amethystBackground,
    userBubble: _amethystUserBubble,
    aiBubble: _amethystAiBubble,
  ),
  _PalettePreset(
    id: 'warm_cocoa',
    name: '蔷薇暮色',
    accent: 0xFFFF8A65,
    chatBg: _roseBackground,
    settingsBg: _roseBackground,
    userBubble: _rubyUserBubble,
    aiBubble: _roseAiBubble,
  ),
];

const List<int> _kAccentSwatches = <int>[
  0xFFF973A8, // Sakura Pink (default)
  0xFFFF8A65, // Peach Coral
  0xFFF6C15B, // Amber Gold
  0xFF4FD1C5, // Mint Teal
  0xFF5BB8FF, // Sky Blue
  0xFFB388FF, // Lavender
  0xFFFFFFFF, // Pure White
];

const List<int> _kBackgroundSwatches = <int>[
  0xFF000000, // OLED black
  LunaColors.warmIvoryArgb, // Warm ivory
  _sapphireBackground,
  _amethystBackground,
  _roseBackground,
  0xFF071714, // Jade
];

const List<int> _kUserBubbleSwatches = <int>[
  LunaColors.defaultUserBubbleArgb, // Garnet
  _rubyUserBubble,
  _sapphireUserBubble,
  _amethystUserBubble,
  0xFF185C54, // Jade
  _ioliteUserBubble,
];

const List<int> _kAiBubbleSwatches = <int>[
  0xFF254452, // Blue fluorite
  LunaColors.defaultAiBubbleArgb, // Blue slate
  _sapphireAiBubble,
  _amethystAiBubble,
  0xFF264239, // Jade
  _roseAiBubble,
];

/// Fullscreen OLED Liquid Glass `外观` page supporting global palettes,
/// accent color, custom chat/settings solid & image backgrounds, and custom
/// user/AI chat bubble colors — all persisted in Rust and applied live.
class AppearanceScreen extends StatefulWidget {
  const AppearanceScreen({super.key});

  static const Key screenKey = Key('luna_appearance_screen');
  static const Key backButtonKey = Key('luna_appearance_back');
  static const Key resetButtonKey = Key('luna_appearance_reset');
  static const Key chatBgImageButtonKey = Key('luna_appearance_chat_bg_img');
  static const Key settingsBgImageButtonKey = Key(
    'luna_appearance_settings_bg_img',
  );

  @override
  State<AppearanceScreen> createState() => _AppearanceScreenState();
}

class _AppearanceScreenState extends State<AppearanceScreen> {
  final ScrollController _scrollController = ScrollController();

  @override
  void dispose() {
    dismissLunaToast();
    _scrollController.dispose();
    super.dispose();
  }

  Future<bool> _save(AppearanceConfigDto next) async {
    HapticFeedback.selectionClick();
    try {
      await LunaRustBridge.updateAppearance(next);
      return true;
    } catch (_) {
      if (mounted) showLunaToast(context, '无法保存外观', isError: true);
      return false;
    }
  }

  Future<void> _applyPreset(_PalettePreset preset) async {
    final AppearanceConfigDto cur = LunaRustBridge.appearanceConfig.value;
    await _save(
      AppearanceConfigDto(
        presetId: preset.id,
        accentColor: preset.accent,
        chatBgColor: preset.chatBg,
        chatBgImagePath: cur.chatBgImagePath,
        settingsBgColor: preset.settingsBg,
        settingsBgImagePath: cur.settingsBgImagePath,
        userBubbleColor: preset.userBubble,
        aiBubbleColor: preset.aiBubble,
      ),
    );
  }

  Future<void> _pickBackgroundImage({required bool isChat}) async {
    HapticFeedback.selectionClick();
    final LunaPickedPhoto? picked = await LunaPhotoPicker.pickPhoto();
    if (picked == null || !mounted) return;
    final String slot = isChat ? 'chat' : 'settings';
    try {
      final String persistedPath = await LunaSecureVault.persistBackgroundImage(
        sourcePath: picked.path,
        slot: slot,
      );
      final AppearanceConfigDto cur = LunaRustBridge.appearanceConfig.value;
      final saved = await _save(
        AppearanceConfigDto(
          presetId: 'custom',
          accentColor: cur.accentColor,
          chatBgColor: cur.chatBgColor,
          chatBgImagePath: isChat ? persistedPath : cur.chatBgImagePath,
          settingsBgColor: cur.settingsBgColor,
          settingsBgImagePath: isChat ? cur.settingsBgImagePath : persistedPath,
          userBubbleColor: cur.userBubbleColor,
          aiBubbleColor: cur.aiBubbleColor,
        ),
      );
      final replaced = isChat ? cur.chatBgImagePath : cur.settingsBgImagePath;
      final unused = saved ? replaced : persistedPath;
      if (unused.isNotEmpty && (!saved || unused != persistedPath)) {
        await LunaSecureVault.clearBackgroundImage(slot, onlyPath: unused);
      }
      if (saved && mounted) {
        showLunaToast(context, isChat ? '已更新聊天背景' : '已更新设置背景');
      }
    } on PlatformException {
      if (mounted) showLunaToast(context, '无法修改背景', isError: true);
    }
  }

  Future<void> _clearBackgroundImage({required bool isChat}) async {
    HapticFeedback.selectionClick();
    try {
      final AppearanceConfigDto cur = LunaRustBridge.appearanceConfig.value;
      final removed = isChat ? cur.chatBgImagePath : cur.settingsBgImagePath;
      final saved = await _save(
        AppearanceConfigDto(
          presetId: 'custom',
          accentColor: cur.accentColor,
          chatBgColor: cur.chatBgColor,
          chatBgImagePath: isChat ? '' : cur.chatBgImagePath,
          settingsBgColor: cur.settingsBgColor,
          settingsBgImagePath: isChat ? cur.settingsBgImagePath : '',
          userBubbleColor: cur.userBubbleColor,
          aiBubbleColor: cur.aiBubbleColor,
        ),
      );
      if (saved && removed.isNotEmpty) {
        await LunaSecureVault.clearBackgroundImage(
          isChat ? 'chat' : 'settings',
          onlyPath: removed,
        );
      }
    } on PlatformException {
      if (mounted) showLunaToast(context, '无法修改背景', isError: true);
    }
  }

  Future<void> _resetDefaults() async {
    HapticFeedback.selectionClick();
    try {
      final cur = LunaRustBridge.appearanceConfig.value;
      final _PalettePreset def = _kPresets.first;
      final saved = await _save(
        AppearanceConfigDto(
          presetId: def.id,
          accentColor: def.accent,
          chatBgColor: def.chatBg,
          chatBgImagePath: '',
          settingsBgColor: def.settingsBg,
          settingsBgImagePath: '',
          userBubbleColor: def.userBubble,
          aiBubbleColor: def.aiBubble,
        ),
      );
      if (!saved) return;
      final chat = cur.chatBgImagePath;
      final settings = cur.settingsBgImagePath;
      if (chat.isNotEmpty) {
        await LunaSecureVault.clearBackgroundImage('chat', onlyPath: chat);
      }
      if (settings.isNotEmpty) {
        await LunaSecureVault.clearBackgroundImage(
          'settings',
          onlyPath: settings,
        );
      }
      if (mounted) showLunaToast(context, '已恢复默认外观');
    } on PlatformException {
      if (mounted) showLunaToast(context, '无法修改背景', isError: true);
    }
  }

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safe = MediaQuery.paddingOf(context);
    final double headerClearance = safe.top + 82.0;

    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (BuildContext context, AppearanceConfigDto cfg, _) {
        final Color accent = Color(cfg.accentColor);
        final bool hasChatImg =
            cfg.chatBgImagePath.isNotEmpty &&
            File(cfg.chatBgImagePath).existsSync();
        final bool hasSettingsImg =
            cfg.settingsBgImagePath.isNotEmpty &&
            File(cfg.settingsBgImagePath).existsSync();

        return Scaffold(
          key: AppearanceScreen.screenKey,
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
                        safe.bottom + 36.0,
                      ),
                      children: <Widget>[
                        // Live miniature chat preview card
                        _buildLivePreviewCard(cfg, hasChatImg),

                        const SizedBox(height: 18.0),

                        // Card 1: 全局配色 + 强调色
                        LiquidGlassCard(
                          borderRadius: 26.0,
                          rimIntensity: 0.62,
                          frostStrength: 0.38,
                          rimAngleRad: -0.42,
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: <Widget>[
                              // Global presets
                              Padding(
                                padding: const EdgeInsets.fromLTRB(
                                  18.0,
                                  16.0,
                                  16.0,
                                  15.0,
                                ),
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: <Widget>[
                                    const Row(
                                      children: <Widget>[
                                        LunaAppearanceGlyph(size: 19.0),
                                        SizedBox(width: 11.0),
                                        Text(
                                          '全局配色',
                                          style: TextStyle(
                                            color: LunaColors.pureWhite,
                                            fontSize: 15.0,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                      ],
                                    ),
                                    const SizedBox(height: 12.0),
                                    SingleChildScrollView(
                                      scrollDirection: Axis.horizontal,
                                      physics: const BouncingScrollPhysics(),
                                      child: Row(
                                        children: _kPresets
                                            .map((_PalettePreset preset) {
                                              final bool active =
                                                  cfg.presetId == preset.id;
                                              return Padding(
                                                padding: const EdgeInsets.only(
                                                  right: 8.0,
                                                ),
                                                child: GestureDetector(
                                                  behavior:
                                                      HitTestBehavior.opaque,
                                                  onTap: () =>
                                                      _applyPreset(preset),
                                                  child: AnimatedContainer(
                                                    duration: const Duration(
                                                      milliseconds: 220,
                                                    ),
                                                    curve: const Cubic(
                                                      0.22,
                                                      1.0,
                                                      0.36,
                                                      1.0,
                                                    ),
                                                    padding:
                                                        const EdgeInsets.symmetric(
                                                          horizontal: 13.0,
                                                          vertical: 9.0,
                                                        ),
                                                    decoration: BoxDecoration(
                                                      color: active
                                                          ? accent.withAlpha(
                                                              0x36,
                                                            )
                                                          : const Color(
                                                              0x12FFFFFF,
                                                            ),
                                                      borderRadius:
                                                          BorderRadius.circular(
                                                            18.0,
                                                          ),
                                                    ),
                                                    child: Row(
                                                      mainAxisSize:
                                                          MainAxisSize.min,
                                                      children: <Widget>[
                                                        Container(
                                                          width: 10.0,
                                                          height: 10.0,
                                                          decoration:
                                                              BoxDecoration(
                                                                shape: BoxShape
                                                                    .circle,
                                                                color: Color(
                                                                  preset.accent,
                                                                ),
                                                              ),
                                                        ),
                                                        const SizedBox(
                                                          width: 7.0,
                                                        ),
                                                        Text(
                                                          preset.name,
                                                          style: TextStyle(
                                                            color: active
                                                                ? LunaColors
                                                                      .pureWhite
                                                                : const Color(
                                                                    0x99FFFFFF,
                                                                  ),
                                                            fontSize: 13.0,
                                                            fontWeight: active
                                                                ? FontWeight
                                                                      .w700
                                                                : FontWeight
                                                                      .w500,
                                                          ),
                                                        ),
                                                      ],
                                                    ),
                                                  ),
                                                ),
                                              );
                                            })
                                            .toList(growable: false),
                                      ),
                                    ),
                                  ],
                                ),
                              ),

                              const LunaGlassCardDivider(indent: 50.0),

                              // Accent color swatches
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
                                    const Row(
                                      children: <Widget>[
                                        LunaSparkleStarGlyph(
                                          size: 19.0,
                                          color: LunaColors.pureWhite,
                                        ),
                                        SizedBox(width: 11.0),
                                        Text(
                                          '强调色',
                                          style: TextStyle(
                                            color: LunaColors.pureWhite,
                                            fontSize: 15.0,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                      ],
                                    ),
                                    const SizedBox(height: 13.0),
                                    Row(
                                      mainAxisAlignment:
                                          MainAxisAlignment.spaceBetween,
                                      children: _kAccentSwatches
                                          .map((int hex) {
                                            return _ColorSwatchDot(
                                              color: Color(hex),
                                              selected: cfg.accentColor == hex,
                                              onTap: () => _save(
                                                AppearanceConfigDto(
                                                  presetId: 'custom',
                                                  accentColor: hex,
                                                  chatBgColor: cfg.chatBgColor,
                                                  chatBgImagePath:
                                                      cfg.chatBgImagePath,
                                                  settingsBgColor:
                                                      cfg.settingsBgColor,
                                                  settingsBgImagePath:
                                                      cfg.settingsBgImagePath,
                                                  userBubbleColor:
                                                      cfg.userBubbleColor,
                                                  aiBubbleColor:
                                                      cfg.aiBubbleColor,
                                                ),
                                              ),
                                            );
                                          })
                                          .toList(growable: false),
                                    ),
                                  ],
                                ),
                              ),
                            ],
                          ),
                        ),

                        const SizedBox(height: 18.0),

                        // Card 2: 聊天背景 + 设置背景 (solid swatches + custom image)
                        LiquidGlassCard(
                          borderRadius: 26.0,
                          rimIntensity: 0.60,
                          frostStrength: 0.40,
                          rimAngleRad: 0.64,
                          child: Column(
                            children: <Widget>[
                              _BackgroundConfigBlock(
                                title: '聊天背景',
                                selectedColor: cfg.chatBgColor,
                                hasImage: hasChatImg,
                                imageButtonKey:
                                    AppearanceScreen.chatBgImageButtonKey,
                                onSelectColor: (int hex) => _save(
                                  AppearanceConfigDto(
                                    presetId: 'custom',
                                    accentColor: cfg.accentColor,
                                    chatBgColor: hex,
                                    chatBgImagePath: '',
                                    settingsBgColor: cfg.settingsBgColor,
                                    settingsBgImagePath:
                                        cfg.settingsBgImagePath,
                                    userBubbleColor: cfg.userBubbleColor,
                                    aiBubbleColor: cfg.aiBubbleColor,
                                  ),
                                ),
                                onPickImage: () =>
                                    _pickBackgroundImage(isChat: true),
                                onClearImage: () =>
                                    _clearBackgroundImage(isChat: true),
                              ),
                              const LunaGlassCardDivider(indent: 50.0),
                              _BackgroundConfigBlock(
                                title: '设置背景',
                                selectedColor: cfg.settingsBgColor,
                                hasImage: hasSettingsImg,
                                imageButtonKey:
                                    AppearanceScreen.settingsBgImageButtonKey,
                                onSelectColor: (int hex) => _save(
                                  AppearanceConfigDto(
                                    presetId: 'custom',
                                    accentColor: cfg.accentColor,
                                    chatBgColor: cfg.chatBgColor,
                                    chatBgImagePath: cfg.chatBgImagePath,
                                    settingsBgColor: hex,
                                    settingsBgImagePath: '',
                                    userBubbleColor: cfg.userBubbleColor,
                                    aiBubbleColor: cfg.aiBubbleColor,
                                  ),
                                ),
                                onPickImage: () =>
                                    _pickBackgroundImage(isChat: false),
                                onClearImage: () =>
                                    _clearBackgroundImage(isChat: false),
                              ),
                            ],
                          ),
                        ),

                        const SizedBox(height: 18.0),

                        // Card 3: 聊天气泡颜色 (我的气泡 + AI 气泡)
                        LiquidGlassCard(
                          borderRadius: 26.0,
                          rimIntensity: 0.58,
                          frostStrength: 0.40,
                          rimAngleRad: -0.96,
                          child: Column(
                            children: <Widget>[
                              _BubbleSwatchBlock(
                                title: '我的气泡',
                                swatches: _kUserBubbleSwatches,
                                selectedHex: cfg.userBubbleColor,
                                onSelect: (int hex) => _save(
                                  AppearanceConfigDto(
                                    presetId: 'custom',
                                    accentColor: cfg.accentColor,
                                    chatBgColor: cfg.chatBgColor,
                                    chatBgImagePath: cfg.chatBgImagePath,
                                    settingsBgColor: cfg.settingsBgColor,
                                    settingsBgImagePath:
                                        cfg.settingsBgImagePath,
                                    userBubbleColor: hex,
                                    aiBubbleColor: cfg.aiBubbleColor,
                                  ),
                                ),
                              ),
                              const LunaGlassCardDivider(indent: 50.0),
                              _BubbleSwatchBlock(
                                title: 'AI 气泡',
                                swatches: _kAiBubbleSwatches,
                                selectedHex: cfg.aiBubbleColor,
                                onSelect: (int hex) => _save(
                                  AppearanceConfigDto(
                                    presetId: 'custom',
                                    accentColor: cfg.accentColor,
                                    chatBgColor: cfg.chatBgColor,
                                    chatBgImagePath: cfg.chatBgImagePath,
                                    settingsBgColor: cfg.settingsBgColor,
                                    settingsBgImagePath:
                                        cfg.settingsBgImagePath,
                                    userBubbleColor: cfg.userBubbleColor,
                                    aiBubbleColor: hex,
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

                Positioned(
                  left: 0.0,
                  right: 0.0,
                  top: 0.0,
                  child: LunaGlassPageHeader(
                    title: '外观',
                    backButtonKey: AppearanceScreen.backButtonKey,
                    backRimAngleRad: -0.32,
                    onBack: () => Navigator.of(context).maybePop(),
                    trailing: LiquidGlassCircleButton(
                      key: AppearanceScreen.resetButtonKey,
                      size: 46.0,
                      rimIntensity: 0.66,
                      rimAngleRad: 0.54,
                      motion: LiquidButtonMotion.dropletSquish,
                      semanticsLabel: '恢复默认外观',
                      onTap: _resetDefaults,
                      child: const LunaRefreshGlyph(size: 19.0),
                    ),
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildLivePreviewCard(AppearanceConfigDto cfg, bool hasChatImg) {
    final Color accent = Color(cfg.accentColor);
    final Color arrowColor = accent.computeLuminance() > 0.72
        ? LunaColors.pureBlack
        : LunaColors.pureWhite;

    return LiquidGlassCard(
      borderRadius: 26.0,
      rimIntensity: 0.56,
      frostStrength: 0.36,
      rimAngleRad: 0.26,
      padding: const EdgeInsets.all(14.0),
      child: ClipRRect(
        borderRadius: BorderRadius.circular(18.0),
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 300),
          curve: const Cubic(0.22, 1.0, 0.36, 1.0),
          color: Color(cfg.chatBgColor),
          child: Stack(
            children: <Widget>[
              if (hasChatImg) ...<Widget>[
                Positioned.fill(
                  child: LunaCoverFileImage(
                    path: cfg.chatBgImagePath,
                    errorBuilder: (_, _, _) => const SizedBox.shrink(),
                  ),
                ),
                const Positioned.fill(
                  child: ColoredBox(color: Color(0x78000000)),
                ),
              ],
              Padding(
                padding: const EdgeInsets.fromLTRB(14.0, 14.0, 14.0, 12.0),
                child: Column(
                  children: <Widget>[
                    Align(
                      alignment: Alignment.centerRight,
                      child: AnimatedContainer(
                        duration: const Duration(milliseconds: 280),
                        curve: const Cubic(0.22, 1.0, 0.36, 1.0),
                        padding: const EdgeInsets.symmetric(
                          horizontal: 14.0,
                          vertical: 8.5,
                        ),
                        decoration: BoxDecoration(
                          color: Color(cfg.userBubbleColor),
                          borderRadius: BorderRadius.circular(18.0),
                          border: Border.all(
                            color: LunaColors.userBubbleBorder,
                            width: 0.5,
                          ),
                        ),
                        child: const Text(
                          '晚风好温柔',
                          style: TextStyle(
                            color: LunaColors.primaryText,
                            fontSize: 13.5,
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 8.0),
                    Row(
                      crossAxisAlignment: CrossAxisAlignment.end,
                      children: <Widget>[
                        AnimatedContainer(
                          duration: const Duration(milliseconds: 280),
                          curve: const Cubic(0.22, 1.0, 0.36, 1.0),
                          padding: const EdgeInsets.symmetric(
                            horizontal: 14.0,
                            vertical: 8.5,
                          ),
                          decoration: BoxDecoration(
                            color: Color(cfg.aiBubbleColor),
                            borderRadius: BorderRadius.circular(18.0),
                            border: Border.all(
                              color: LunaColors.aiBubbleBorder,
                              width: 0.5,
                            ),
                          ),
                          child: const Text(
                            '我一直都在呀',
                            style: TextStyle(
                              color: LunaColors.primaryText,
                              fontSize: 13.5,
                            ),
                          ),
                        ),
                        const Spacer(),
                        AnimatedContainer(
                          duration: const Duration(milliseconds: 260),
                          curve: const Cubic(0.22, 1.0, 0.36, 1.0),
                          width: 30.0,
                          height: 30.0,
                          decoration: BoxDecoration(
                            shape: BoxShape.circle,
                            color: accent,
                          ),
                          alignment: Alignment.center,
                          child: LunaUpArrowGlyph(
                            size: 14.0,
                            color: arrowColor,
                          ),
                        ),
                      ],
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _BackgroundConfigBlock extends StatelessWidget {
  const _BackgroundConfigBlock({
    required this.title,
    required this.selectedColor,
    required this.hasImage,
    required this.imageButtonKey,
    required this.onSelectColor,
    required this.onPickImage,
    required this.onClearImage,
  });

  final String title;
  final int selectedColor;
  final bool hasImage;
  final Key imageButtonKey;
  final ValueChanged<int> onSelectColor;
  final VoidCallback onPickImage;
  final VoidCallback onClearImage;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(18.0, 15.0, 16.0, 15.0),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Row(
            children: <Widget>[
              const LunaPhotoGlyph(size: 18.5),
              const SizedBox(width: 11.0),
              Text(
                title,
                style: const TextStyle(
                  color: LunaColors.pureWhite,
                  fontSize: 15.0,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const Spacer(),
              if (hasImage)
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTap: onClearImage,
                  child: const Padding(
                    padding: EdgeInsets.symmetric(
                      horizontal: 8.0,
                      vertical: 4.0,
                    ),
                    child: LunaTrashGlyph(size: 15.5, color: Color(0x99FFFFFF)),
                  ),
                ),
              GestureDetector(
                key: imageButtonKey,
                behavior: HitTestBehavior.opaque,
                onTap: onPickImage,
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 11.0,
                    vertical: 6.0,
                  ),
                  decoration: BoxDecoration(
                    color: hasImage
                        ? const Color(0x2AFFFFFF)
                        : const Color(0x14FFFFFF),
                    borderRadius: BorderRadius.circular(14.0),
                  ),
                  child: Text(
                    hasImage ? '更换图片' : '相册图片',
                    style: const TextStyle(
                      color: LunaColors.pureWhite,
                      fontSize: 12.0,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(height: 13.0),
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: _kBackgroundSwatches
                .map((int hex) {
                  return _ColorSwatchDot(
                    color: Color(hex),
                    selected: !hasImage && selectedColor == hex,
                    showDarkRing: true,
                    onTap: () => onSelectColor(hex),
                  );
                })
                .toList(growable: false),
          ),
        ],
      ),
    );
  }
}

class _BubbleSwatchBlock extends StatelessWidget {
  const _BubbleSwatchBlock({
    required this.title,
    required this.swatches,
    required this.selectedHex,
    required this.onSelect,
  });

  final String title;
  final List<int> swatches;
  final int selectedHex;
  final ValueChanged<int> onSelect;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(18.0, 15.0, 18.0, 16.0),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Row(
            children: <Widget>[
              const LunaBubbleGlyph(size: 19.0),
              const SizedBox(width: 11.0),
              Text(
                title,
                style: const TextStyle(
                  color: LunaColors.pureWhite,
                  fontSize: 15.0,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ],
          ),
          const SizedBox(height: 13.0),
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: swatches
                .map((int hex) {
                  return _ColorSwatchDot(
                    color: Color(hex),
                    selected: selectedHex == hex,
                    showDarkRing: true,
                    onTap: () => onSelect(hex),
                  );
                })
                .toList(growable: false),
          ),
        ],
      ),
    );
  }
}

class _ColorSwatchDot extends StatelessWidget {
  const _ColorSwatchDot({
    required this.color,
    required this.selected,
    required this.onTap,
    this.showDarkRing = false,
  });

  final Color color;
  final bool selected;
  final VoidCallback onTap;
  final bool showDarkRing;

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: onTap,
      child: AnimatedScale(
        scale: selected ? 1.07 : 1.0,
        duration: const Duration(milliseconds: 240),
        curve: const Cubic(0.20, 1.12, 0.30, 1.0),
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 220),
          curve: const Cubic(0.22, 1.0, 0.36, 1.0),
          width: 34.0,
          height: 34.0,
          padding: const EdgeInsets.all(3.0),
          decoration: BoxDecoration(
            shape: BoxShape.circle,
            border: Border.all(
              color: selected
                  ? LunaColors.pureWhite
                  : (showDarkRing
                        ? const Color(0x36FFFFFF)
                        : Colors.transparent),
              width: selected ? 2.0 : 0.9,
            ),
          ),
          child: DecoratedBox(
            decoration: BoxDecoration(shape: BoxShape.circle, color: color),
          ),
        ),
      ),
    );
  }
}
