import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/appearance_screen.dart';
import 'package:luna/screens/character_memory_screen.dart';
import 'package:luna/screens/customize_screen.dart';
import 'package:luna/screens/immersive_mode_screen.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_page_route.dart';

/// Ultra-minimal fullscreen OLED Liquid Glass `设置` page:
/// - Capsule Island 1: `自定义` + `人设` + `沉浸模式` (shared glass island with hairline dividers)
/// - Capsule Bar 2: `外观`
/// - Capsule Bar 3: `关于 Luna`
class SettingsScreen extends StatefulWidget {
  const SettingsScreen({super.key});

  static const Key screenKey = Key('luna_settings_screen');
  static const Key backButtonKey = Key('luna_settings_back');
  static const Key infoButtonKey = Key('luna_settings_info');
  static const Key customizeEntryKey = Key('luna_settings_customize_entry');
  static const Key personaEntryKey = Key('luna_settings_persona_entry');
  static const Key immersiveEntryKey = Key('luna_settings_immersive_entry');
  static const Key memoryEntryKey = Key('luna_settings_memory_entry');
  static const Key currentPersonaKey = Key('luna_settings_current_persona');
  static const Key appearanceEntryKey = Key('luna_settings_appearance_entry');
  static const Key aboutRowKey = Key('luna_settings_about');

  @override
  State<SettingsScreen> createState() => _SettingsScreenState();
}

class _SettingsScreenState extends State<SettingsScreen> {
  final ScrollController _scrollController = ScrollController();

  @override
  void dispose() {
    _scrollController.dispose();
    super.dispose();
  }

  void _pushScreen(Widget page) {
    HapticFeedback.selectionClick();
    Navigator.of(context).push<void>(
      LunaGlassPageRoute<void>(builder: (_) => page),
    );
  }

  void _showAboutSheet() {
    HapticFeedback.selectionClick();
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: Colors.transparent,
      barrierColor: const Color(0xCC000000),
      builder: (BuildContext sheetContext) {
        final double safeBottom = MediaQuery.paddingOf(sheetContext).bottom;
        return Padding(
          padding: EdgeInsets.fromLTRB(16.0, 0.0, 16.0, safeBottom + 16.0),
          child: LiquidGlassCard(
            borderRadius: 28.0,
            rimIntensity: 0.58,
            rimAngleRad: 0.42,
            padding: const EdgeInsets.fromLTRB(22.0, 24.0, 22.0, 20.0),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                const Row(
                  crossAxisAlignment: CrossAxisAlignment.end,
                  children: <Widget>[
                    LunaWordmark(height: 25.0),
                    SizedBox(width: 10.0),
                    Padding(
                      padding: EdgeInsets.only(bottom: 2.0),
                      child: Text(
                        'v1.0.0',
                        style: TextStyle(
                          color: Color(0x78FFFFFF),
                          fontSize: 13.0,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 14.0),
                const Text(
                  'AI 沉浸式对话聊天应用',
                  style: TextStyle(
                    color: LunaColors.pureWhite,
                    fontSize: 15.0,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: 6.0),
                const Text(
                  '使用 Dart (Flutter)、Rust、Kotlin 与 GLSL 构建',
                  style: TextStyle(
                    color: Color(0x96FFFFFF),
                    fontSize: 13.0,
                    height: 1.4,
                  ),
                ),
                const SizedBox(height: 20.0),
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTap: () => Navigator.of(sheetContext).pop(),
                  child: Container(
                    width: double.infinity,
                    height: 44.0,
                    alignment: Alignment.center,
                    decoration: BoxDecoration(
                      color: const Color(0x1AFFFFFF),
                      borderRadius: BorderRadius.circular(22.0),
                    ),
                    child: const Text(
                      '好的',
                      style: TextStyle(
                        color: LunaColors.pureWhite,
                        fontSize: 14.5,
                        fontWeight: FontWeight.w600,
                      ),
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

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safe = MediaQuery.paddingOf(context);
    final double headerClearance = safe.top + 82.0;

    return ValueListenableBuilder<ProviderConfigDto>(
      valueListenable: LunaRustBridge.providerConfig,
      builder: (BuildContext context, ProviderConfigDto provider, _) {
        return ValueListenableBuilder<PersonaConfigDto>(
          valueListenable: LunaRustBridge.personaConfig,
          builder: (BuildContext context, PersonaConfigDto persona, _) {
            return ValueListenableBuilder<ImmersiveModeConfigDto>(
              valueListenable: LunaRustBridge.immersiveConfig,
              builder: (BuildContext context, ImmersiveModeConfigDto imm, _) {
                return Scaffold(
                  key: SettingsScreen.screenKey,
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
                                // Island 1: `自定义` + `人设` + `沉浸模式` sharing one Liquid Glass island
                                LiquidGlassCard(
                                  borderRadius: 26.0,
                                  rimIntensity: 0.62,
                                  frostStrength: 0.38,
                                  rimAngleRad: -0.38,
                                  rimSpread: -0.06,
                                  child: Column(
                                    children: <Widget>[
                                      _SettingsRow(
                                        rowKey:
                                            SettingsScreen.customizeEntryKey,
                                        icon: const LunaCustomizeGlyph(
                                          size: 20.0,
                                          color: LunaColors.pureWhite,
                                        ),
                                        title: '自定义',
                                        trailingText: provider.primaryModel,
                                        onTap: () => _pushScreen(
                                          const CustomizeScreen(),
                                        ),
                                      ),
                                      const LunaGlassCardDivider(indent: 52.0),
                                      _SettingsRow(
                                        rowKey: SettingsScreen.personaEntryKey,
                                        icon: const LunaPersonaGlyph(
                                          size: 20.0,
                                          color: LunaColors.pureWhite,
                                        ),
                                        title: '人设',
                                        trailingText: persona.name,
                                        onTap: () => _pushScreen(
                                          const PersonaScreen(),
                                        ),
                                      ),
                                      const LunaGlassCardDivider(indent: 52.0),
                                      _SettingsRow(
                                        rowKey:
                                            SettingsScreen.immersiveEntryKey,
                                        icon: const LunaImmersiveHeartGlyph(
                                          size: 20.0,
                                          color: LunaColors.pureWhite,
                                        ),
                                        title: '沉浸模式',
                                        trailingText: imm.enabled ? '已开启' : '',
                                        onTap: () => _pushScreen(
                                          const ImmersiveModeScreen(),
                                        ),
                                      ),
                                      const LunaGlassCardDivider(indent: 52.0),
                                      ValueListenableBuilder<
                                        CharacterMemoryVaultDto
                                      >(
                                        valueListenable:
                                            LunaRustBridge
                                                .activeCharacterMemory,
                                        builder: (
                                          BuildContext context,
                                          CharacterMemoryVaultDto vault,
                                          _,
                                        ) {
                                          final int n = vault.entries.length;
                                          return _SettingsRow(
                                            rowKey:
                                                SettingsScreen.memoryEntryKey,
                                            icon: const LunaMemoryGlyph(
                                              size: 19.5,
                                              color: LunaColors.pureWhite,
                                            ),
                                            title: '记忆摘要',
                                            trailingText: n > 0 ? '$n 条' : '',
                                            onTap: () => _pushScreen(
                                              const CharacterMemoryScreen(),
                                            ),
                                          );
                                        },
                                      ),
                                    ],
                                  ),
                                ),

                                const SizedBox(height: 16.0),

                                // Global Character Card quick selector (`当前人设`) below the Persona island
                                const LunaCurrentPersonaDropletBar(
                                  barKey: SettingsScreen.currentPersonaKey,
                                  rimAngleRad: 0.28,
                                ),

                                const SizedBox(height: 18.0),

                                // Capsule 2: `外观`
                                LiquidGlassCard(
                                  borderRadius: 26.0,
                                  rimIntensity: 0.60,
                                  frostStrength: 0.40,
                                  rimAngleRad: 0.64,
                                  rimSpread: 0.04,
                                  child: _SettingsRow(
                                    rowKey: SettingsScreen.appearanceEntryKey,
                                    icon: const LunaAppearanceGlyph(
                                      size: 20.0,
                                      color: LunaColors.pureWhite,
                                    ),
                                    title: '外观',
                                    onTap: () =>
                                        _pushScreen(const AppearanceScreen()),
                                  ),
                                ),

                                const SizedBox(height: 18.0),

                                // Capsule 3: `关于 Luna`
                                LiquidGlassCard(
                                  borderRadius: 26.0,
                                  rimIntensity: 0.56,
                                  frostStrength: 0.40,
                                  rimAngleRad: -0.98,
                                  rimSpread: 0.08,
                                  child: _SettingsRow(
                                    rowKey: SettingsScreen.aboutRowKey,
                                    icon: const LunaInfoGlyph(
                                      size: 20.0,
                                      color: LunaColors.pureWhite,
                                    ),
                                    title: '关于 Luna',
                                    trailingText: 'v1.0.0',
                                    onTap: _showAboutSheet,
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
                            title: '设置',
                            backButtonKey: SettingsScreen.backButtonKey,
                            backRimAngleRad: -0.32,
                            onBack: () => Navigator.of(context).maybePop(),
                            trailing: LiquidGlassCircleButton(
                              key: SettingsScreen.infoButtonKey,
                              size: 46.0,
                              rimIntensity: 0.66,
                              rimAngleRad: 0.56,
                              rimSpread: 0.06,
                              motion: LiquidButtonMotion.dropletSquish,
                              semanticsLabel: '关于 Luna',
                              onTap: _showAboutSheet,
                              child: const LunaInfoGlyph(size: 20.0),
                            ),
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
      },
    );
  }
}

class _SettingsRow extends StatelessWidget {
  const _SettingsRow({
    this.rowKey,
    required this.icon,
    required this.title,
    this.trailingText,
    required this.onTap,
  });

  final Key? rowKey;
  final Widget icon;
  final String title;
  final String? trailingText;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final String? value =
        (trailingText != null && trailingText!.trim().isNotEmpty)
            ? trailingText!.trim()
            : null;
    return Material(
      color: Colors.transparent,
      child: InkWell(
        key: rowKey,
        onTap: onTap,
        splashColor: const Color(0x14FFFFFF),
        highlightColor: const Color(0x0BFFFFFF),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 18.0, vertical: 17.0),
          child: Row(
            children: <Widget>[
              SizedBox(width: 22.0, child: Center(child: icon)),
              const SizedBox(width: 14.0),
              Text(
                title,
                style: const TextStyle(
                  color: LunaColors.pureWhite,
                  fontSize: 15.5,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(width: 12.0),
              Expanded(
                child: value == null
                    ? const SizedBox.shrink()
                    : Text(
                        value,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        textAlign: TextAlign.end,
                        style: const TextStyle(
                          color: Color(0x78FFFFFF),
                          fontSize: 13.5,
                        ),
                      ),
              ),
              const SizedBox(width: 6.0),
              const LunaChevronRightGlyph(size: 15.5),
            ],
          ),
        ),
      ),
    );
  }
}
