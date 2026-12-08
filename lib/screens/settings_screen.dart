import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/appearance_screen.dart';
import 'package:luna/screens/luna_character_card_transfer.dart';
import 'package:luna/screens/luna_diagnostics_screen.dart';
import 'package:luna/screens/luna_sticker_library_screen.dart';
import 'package:luna/screens/proactive_settings_screen.dart';
import 'package:luna/screens/role_settings_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_sticker_library.dart';
import 'package:luna/services/luna_user_profile.dart';
import 'package:luna/services/luna_updates.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_floating_navigation_dock.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_glass_text_editor.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_update_island.dart';

class SettingsScreen extends StatefulWidget {
  const SettingsScreen({super.key, this.embeddedInTab = false});

  /// When true, renders as Tab 3 (`我`) with no back button and bottom dock clearance.
  final bool embeddedInTab;

  static const Key screenKey = Key('luna_settings_screen');
  static const Key backButtonKey = Key('luna_settings_back');
  static const Key nicknameKey = Key('luna_settings_nickname');
  static const Key genderKey = Key('luna_settings_gender');
  static const Key personaEntryKey = Key('luna_settings_persona_entry');
  static const Key memoryEntryKey = Key('luna_settings_memory_entry');
  static const Key stickerEntryKey = Key('luna_settings_sticker_entry');
  static const Key appearanceEntryKey = Key('luna_settings_appearance_entry');
  static const Key specialEntryKey = Key('luna_settings_special_entry');
  static const Key aboutRowKey = Key('luna_settings_about');

  @override
  State<SettingsScreen> createState() => _SettingsScreenState();
}

class _SettingsScreenState extends State<SettingsScreen> {
  final ScrollController _scrollController = ScrollController();
  final Future<LunaAppInfo?> _appInfo = LunaUpdates.appInfo();
  bool _checking = false;
  bool _editingNickname = false;
  bool _transferringCharacterCards = false;

  Future<void> _transferCharacterCards(
    Future<void> Function(BuildContext) transfer,
  ) async {
    if (_transferringCharacterCards) return;
    _transferringCharacterCards = true;
    try {
      await transfer(context);
    } finally {
      _transferringCharacterCards = false;
    }
  }

  @override
  void initState() {
    super.initState();
    if (!widget.embeddedInTab) {
      runLunaDetached(LunaUserProfile.load(), LunaEvent.storageFailed);
      runLunaDetached(LunaStickerLibrary.ai.load(), LunaEvent.storageFailed);
    }
  }

  Future<void> _editNickname(BuildContext context, String nickname) async {
    if (_editingNickname) return;
    _editingNickname = true;
    try {
      final next = await showLunaGlassTextEditor(
        context,
        title: '用户昵称',
        initialText: nickname,
        limit: 32,
        fieldKey: const Key('luna_user_nickname_edit'),
      );
      if (next != null && next != nickname) await LunaUserProfile.save(next);
    } catch (_) {
      if (context.mounted) showLunaToast(context, '昵称未保存', isError: true);
    } finally {
      _editingNickname = false;
    }
  }

  Future<void> _toggleGender(BuildContext context, String gender) async {
    HapticFeedback.selectionClick();
    try {
      await LunaUserProfile.toggleGender(gender);
    } catch (_) {
      if (context.mounted) showLunaToast(context, '性别未保存', isError: true);
    }
  }

  Future<void> _checkUpdate() async {
    if (_checking) return;
    HapticFeedback.selectionClick();
    setState(() => _checking = true);
    try {
      await checkAndShowLunaUpdate(context, manual: true);
    } finally {
      if (mounted) setState(() => _checking = false);
    }
  }

  Future<void> _openRepository(BuildContext sheetContext) async {
    try {
      await LunaUpdates.openGithub();
    } on Exception {
      if (sheetContext.mounted) {
        showLunaToast(sheetContext, '无法打开浏览器', isError: true);
      }
    }
  }

  @override
  void dispose() {
    _scrollController.dispose();
    super.dispose();
  }

  void _pushScreen(Widget page) {
    HapticFeedback.selectionClick();
    Navigator.of(context)
        .push<void>(LunaGlassPageRoute<void>(builder: (_) => page));
  }

  void _showAboutSheet(BuildContext anchor) {
    HapticFeedback.selectionClick();
    showLunaGlassPopup<void>(
      anchor,
      alignment: Alignment.bottomCenter,
      builder: (BuildContext sheetContext) {
        final Color foreground = LunaBackdropStyle.glassForegroundOf(
          sheetContext,
        );
        final bool isLight =
            LunaBackdropStyle.glassToneOf(sheetContext) == LunaGlassTone.light;
        final Color neutralCrystalVeil = isLight
            ? Colors.white.withValues(alpha: 0.72)
            : Colors.black.withValues(alpha: 0.54);
        return Padding(
          padding: const EdgeInsets.fromLTRB(16.0, 0.0, 16.0, 16.0),
          child: LiquidGlassCard(
            accentTint: 0.0,
            frostStrength: 0.64,
            borderRadius: 28.0,
            rimIntensity: 0.78,
            rimAngleRad: 0.42,
            child: ColoredBox(
              color: neutralCrystalVeil,
              child: Padding(
                padding: const EdgeInsets.fromLTRB(22.0, 24.0, 22.0, 20.0),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Row(
                      crossAxisAlignment: CrossAxisAlignment.end,
                      children: <Widget>[
                        LunaGlyph.wordmark(height: 25.0, color: foreground),
                        const SizedBox(width: 10.0),
                        Padding(
                          padding: const EdgeInsets.only(bottom: 2.0),
                          child: FutureBuilder<LunaAppInfo?>(
                            future: _appInfo,
                            builder: (_, snapshot) => Text(
                              snapshot.data == null
                                  ? ''
                                  : 'v${snapshot.data!.version}',
                              style: TextStyle(
                                color: foreground.withValues(alpha: .64),
                                fontSize: 13,
                                fontWeight: FontWeight.w500,
                                decoration: TextDecoration.none,
                              ),
                            ),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 14.0),
                    TextButton(
                      style: TextButton.styleFrom(
                        foregroundColor: foreground,
                        padding: EdgeInsets.zero,
                        alignment: Alignment.centerLeft,
                      ),
                      onPressed: () => _openRepository(sheetContext),
                      child: Text(
                        LunaUpdates.repo,
                        style: TextStyle(
                          color: foreground,
                          fontSize: 14,
                          decoration: TextDecoration.underline,
                          decorationColor: foreground.withValues(alpha: 0.55),
                        ),
                      ),
                    ),
                    const SizedBox(height: 6.0),
                    Text(
                      '作者 · younai666',
                      style: TextStyle(
                        color: foreground.withValues(alpha: .72),
                        fontSize: 13.0,
                        height: 1.4,
                        decoration: TextDecoration.none,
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
                          color: foreground.withValues(alpha: .11),
                          borderRadius: BorderRadius.circular(22.0),
                        ),
                        child: Text(
                          '好的',
                          style: TextStyle(
                            color: foreground,
                            fontSize: 14.5,
                            fontWeight: FontWeight.w600,
                            decoration: TextDecoration.none,
                          ),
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

  @override
  Widget build(BuildContext context) {
    final double bottomPad = widget.embeddedInTab
        ? LunaFloatingNavigationDock.insetOf(context) -
              MediaQuery.paddingOf(context).bottom
        : 32.0;
    return LunaSettingsPage(
      screenKey: SettingsScreen.screenKey,
      controller: _scrollController,
      adaptiveGlass: true,
      bottomPadding: bottomPad < 32.0 ? 32.0 : bottomPad,
      header: LunaGlassPageHeader(
        title: widget.embeddedInTab ? '我' : '设置',
        backButtonKey: widget.embeddedInTab
            ? null
            : SettingsScreen.backButtonKey,
        backRimAngleRad: -0.32,
        onBack: widget.embeddedInTab
            ? null
            : () => Navigator.of(context).maybePop(),
        alignTitleStart: widget.embeddedInTab,
      ),
      buildChildren: (BuildContext context) {
        return [
          LiquidGlassCard(
            borderRadius: 26,
            child: Column(
              children: [
                ValueListenableBuilder(
                  valueListenable: LunaUserProfile.nickname,
                  builder: (_, nickname, _) => LunaSettingsRow(
                    rowKey: SettingsScreen.nicknameKey,
                    leading: const SizedBox.shrink(),
                    title: nickname.isEmpty ? '用户昵称' : nickname,
                    onTap: () => _editNickname(context, nickname),
                  ),
                ),
                const LunaGlassCardDivider(),
                LunaSettingsRow(
                  leading: const SizedBox.shrink(),
                  title: '性别',
                  showChevron: false,
                  verticalPadding: 9,
                  onTap: null,
                  trailing: SizedBox(
                    width: 96,
                    child: ValueListenableBuilder(
                      valueListenable: LunaUserProfile.gender,
                      builder: (context, gender, _) {
                        const choices = ['男', '女'];
                        return LunaSlidingLiquidSegment(
                          key: SettingsScreen.genderKey,
                          labels: choices,
                          selectedIndex: choices.indexOf(gender),
                          accent: LunaColors.accentOnGlass(
                            context,
                            Theme.of(context).colorScheme.primary,
                          ),
                          onSelected: (index) =>
                              _toggleGender(context, choices[index]),
                        );
                      },
                    ),
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 18),
          LiquidGlassCard(
            borderRadius: 26.0,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                ValueListenableBuilder(
                  valueListenable: LunaRustBridge.personaLibrary,
                  builder: (_, library, _) => LunaSettingsRow(
                    rowKey: SettingsScreen.personaEntryKey,
                    icon: (color) => LunaGlyph.persona(size: 20, color: color),
                    title: '人设集',
                    trailingText: '${library.cards.length} 张',
                    onTap: () => _pushScreen(const PersonaCollectionScreen()),
                  ),
                ),
                const LunaGlassCardDivider(indent: 52),
                LunaSettingsRow(
                  rowKey: SettingsScreen.memoryEntryKey,
                  icon: (color) => LunaGlyph.memory(size: 20, color: color),
                  title: '记忆集',
                  onTap: () => _pushScreen(const MemoryCollectionScreen()),
                ),
                const LunaGlassCardDivider(indent: 52),
                ListenableBuilder(
                  listenable: LunaStickerLibrary.ai.changes,
                  builder: (_, _) => LunaSettingsRow(
                    rowKey: SettingsScreen.stickerEntryKey,
                    icon: (color) => LunaGlyph.sticker(size: 20, color: color),
                    title: '表情集',
                    trailingText: '${LunaStickerLibrary.ai.items.length} 张',
                    onTap: () =>
                        _pushScreen(const LunaStickerLibraryScreen(ai: true)),
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 18),
          _settingsCapsule(
            LunaSettingsRow(
              rowKey: SettingsScreen.appearanceEntryKey,
              icon: (color) => LunaGlyph.appearance(size: 20.0, color: color),
              title: '外观',
              onTap: () => _pushScreen(const AppearanceScreen()),
            ),
          ),
          const SizedBox(height: 18.0),
          _settingsCapsule(
            LunaSettingsRow(
              rowKey: SettingsScreen.specialEntryKey,
              icon: (color) => LunaGlyph.sparkleStar(color: color),
              title: '特殊',
              onTap: () => _pushScreen(const SpecialSettingsScreen()),
            ),
          ),
          const SizedBox(height: 18.0),

          LiquidGlassCard(
            borderRadius: 26.0,
            rimIntensity: 0.56,
            frostStrength: 0.40,
            rimAngleRad: -0.98,
            rimSpread: 0.08,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                LunaSettingsRow(
                  icon: (color) => LunaGlyph.upArrow(color: color, size: 20),
                  title: '角色卡导出',
                  onTap: () =>
                      _transferCharacterCards(LunaCharacterCardTransfer.export),
                ),
                const LunaGlassCardDivider(),
                LunaSettingsRow(
                  icon: (color) => LunaGlyph.downArrow(color: color, size: 20),
                  title: '角色卡导入',
                  onTap: () =>
                      _transferCharacterCards(LunaCharacterCardTransfer.import),
                ),
                const LunaGlassCardDivider(),
                LunaSettingsRow(
                  rowKey: const Key('luna_settings_update'),
                  icon: (color) =>
                      LunaGlyph.systemUpdate(color: color, size: 20),
                  title: '检查更新',
                  trailingText: _checking ? '检查中…' : null,
                  onTap: _checkUpdate,
                ),
                const LunaGlassCardDivider(),
                LunaSettingsRow(
                  rowKey: const Key('luna_settings_diagnostics'),
                  icon: (color) => LunaGlyph.receipt(color: color, size: 20),
                  title: '全局日志',
                  onTap: () => _pushScreen(const LunaDiagnosticsScreen()),
                ),
                const LunaGlassCardDivider(),
                FutureBuilder<LunaAppInfo?>(
                  future: _appInfo,
                  builder: (_, snapshot) => Builder(
                    builder: (anchor) => LunaSettingsRow(
                      rowKey: SettingsScreen.aboutRowKey,
                      icon: (color) => LunaGlyph.info(size: 20, color: color),
                      title: '关于 Luna',
                      trailingText: snapshot.data == null
                          ? null
                          : 'v${snapshot.data!.version}',
                      onTap: () => _showAboutSheet(anchor),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ];
      },
    );
  }
}

class SpecialSettingsScreen extends StatefulWidget {
  const SpecialSettingsScreen({super.key});

  static const Key screenKey = Key('luna_special_settings_screen');
  static const Key backButtonKey = Key('luna_special_settings_back');
  static const Key proactiveEntryKey = Key('luna_settings_proactive_entry');

  @override
  State<SpecialSettingsScreen> createState() => _SpecialSettingsScreenState();
}

class _SpecialSettingsScreenState extends State<SpecialSettingsScreen> {
  final _scrollController = ScrollController();

  @override
  void initState() {
    super.initState();
    unawaited(LunaRustBridge.loadProactiveConfigs());
  }

  @override
  void dispose() {
    _scrollController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return LunaSettingsPage(
      screenKey: SpecialSettingsScreen.screenKey,
      controller: _scrollController,
      adaptiveGlass: true,
      header: LunaGlassPageHeader(
        title: '特殊',
        backButtonKey: SpecialSettingsScreen.backButtonKey,
        onBack: () => Navigator.of(context).maybePop(),
      ),
      children: [
        ValueListenableBuilder<List<LunaProactiveRoleConfig>>(
          valueListenable: LunaRustBridge.proactiveConfigs,
          builder: (_, configs, _) {
            final enabledCount = configs
                .where((config) => config.enabled)
                .length;
            return _settingsCapsule(
              LunaSettingsRow(
                rowKey: SpecialSettingsScreen.proactiveEntryKey,
                icon: (color) => LunaGlyph.proactive(color: color),
                title: 'AI主动发消息',
                trailingText: enabledCount > 0 ? '已开启 $enabledCount 个' : '已关闭',
                highlightValue: enabledCount > 0,
                onTap: () {
                  HapticFeedback.selectionClick();
                  Navigator.of(context).push<void>(
                    LunaGlassPageRoute<void>(
                      builder: (_) => const ProactiveSettingsScreen(),
                    ),
                  );
                },
              ),
            );
          },
        ),
      ],
    );
  }
}

Widget _settingsCapsule(LunaSettingsRow row) => LiquidGlassCard(
  borderRadius: 26.0,
  rimIntensity: 0.60,
  frostStrength: 0.40,
  rimAngleRad: 0.64,
  rimSpread: 0.04,
  child: row,
);
