import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/appearance_screen.dart';
import 'package:luna/screens/customize_screen.dart';
import 'package:luna/screens/luna_backup.dart';
import 'package:luna/screens/luna_diagnostics_screen.dart';
import 'package:luna/screens/luna_sticker_library_screen.dart';
import 'package:luna/screens/proactive_settings_screen.dart';
import 'package:luna/screens/role_settings_screen.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_sticker_library.dart';
import 'package:luna/services/luna_updates.dart';
import 'package:luna/services/luna_user_profile.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_floating_navigation_dock.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';
import 'package:luna/widgets/luna_update_island.dart';

class SettingsScreen extends StatefulWidget {
  const SettingsScreen({super.key, this.embeddedInTab = false});

  /// When true, renders as Tab 3 (`我`) with no back button and bottom dock clearance.
  final bool embeddedInTab;

  static const Key screenKey = Key('luna_settings_screen');
  static const Key backButtonKey = Key('luna_settings_back');
  static const Key nicknameKey = Key('luna_settings_nickname');
  static const Key genderKey = Key('luna_settings_gender');
  static const Key modelEntryKey = Key('luna_settings_model_entry');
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
  bool _transferring = false;

  Future<void> _transfer(BuildContext anchor) async {
    if (_transferring) return;
    bool started = false;
    try {
      await showLunaTransfer(
        anchor,
        onActionStarted: () {
          started = true;
          if (mounted) setState(() => _transferring = true);
        },
      );
    } finally {
      if (started && mounted) setState(() => _transferring = false);
    }
  }

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) {
        runLunaDetached(_loadGroupSummary(), LunaEvent.storageFailed);
      }
    });
    if (!widget.embeddedInTab) {
      runLunaDetached(LunaUserProfile.load(), LunaEvent.storageFailed);
      runLunaDetached(LunaStickerLibrary.ai.load(), LunaEvent.storageFailed);
    }
  }

  Future<void> _loadGroupSummary() async {
    await LunaRustBridge.ensureInitialized();
    if (mounted && LunaRustBridge.hasMemoryStorage) {
      await LunaGroupBridge.loadProactiveGroups(DateTime.now());
    }
  }

  Future<void> _editNickname(BuildContext context, String nickname) async {
    if (_editingNickname) return;
    _editingNickname = true;
    try {
      final String? next = await showLunaPrismSnapSheet<String>(
        context: context,
        minContentHeight: 224.0,
        detents: const <double>[0.24, 0.65],
        builder: (BuildContext sheetContext, ScrollController? _) =>
            _LunaNicknameEditSheet(initialText: nickname),
      );
      if (next != null && next != nickname) await LunaUserProfile.save(next);
    } catch (_) {
      if (context.mounted) showLunaToast(context, '昵称未保存', isError: true);
    } finally {
      _editingNickname = false;
    }
  }

  Future<void> _toggleGender(BuildContext context, String gender) async {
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
    Navigator.of(context)
        .push<void>(LunaGlassPageRoute<void>(builder: (_) => page));
  }

  void _showAboutSheet(BuildContext anchor) {
    unawaited(
      showLunaPrismSnapSheet<void>(
        context: anchor,
        minContentHeight: 256.0,
        detents: const <double>[0.24, 0.65],
        builder: (BuildContext sheetContext, ScrollController? _) {
          final prism.ColorScheme scheme = prism.Theme.of(sheetContext)
              .colorScheme;
          final bool isLiquid =
              LunaThemeScope.surfaceStyleOf(sheetContext) ==
              LunaSurfaceStyle.liquidGlass;
          final Color foreground = isLiquid
              ? LunaBackdropStyle.glassForegroundOf(sheetContext)
              : scheme.onSurface;
          final Color secondary = isLiquid
              ? foreground.withValues(alpha: 0.72)
              : scheme.onSurfaceVariant;
          final Color buttonFill = isLiquid
              ? foreground.withValues(alpha: 0.12)
              : scheme.surfaceContainerHigh;
          final Color linkFill = isLiquid
              ? foreground.withValues(alpha: 0.08)
              : prism.SurfaceLevel.card.colorOf(scheme);

          return LunaPrismSheetContent(
            padding: const EdgeInsets.fromLTRB(22.0, 14.0, 22.0, 18.0),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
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
                            color: secondary,
                            fontSize: 13.0,
                            fontWeight: FontWeight.w500,
                            decoration: TextDecoration.none,
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 14.0),
                prism.PressSurface(
                  fill: linkFill,
                  shape: prism.AppShape.all(prism.AppCorner.lg),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 14.0,
                    vertical: 12.0,
                  ),
                  onPressed: () {
                    HapticFeedback.selectionClick();
                    unawaited(_openRepository(sheetContext));
                  },
                  child: Row(
                    children: <Widget>[
                      LunaGlyph.globeLink(size: 17.5, color: secondary),
                      const SizedBox(width: 10.0),
                      Expanded(
                        child: Text(
                          LunaUpdates.repo,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            color: foreground,
                            fontSize: 14.0,
                            fontWeight: FontWeight.w500,
                            decoration: TextDecoration.none,
                          ),
                        ),
                      ),
                      const SizedBox(width: 6.0),
                      LunaGlyph.chevronRight(size: 15.0, color: secondary),
                    ],
                  ),
                ),
                const SizedBox(height: 10.0),
                Text(
                  '作者 · younai666',
                  style: TextStyle(
                    color: secondary,
                    fontSize: 13.0,
                    height: 1.4,
                    decoration: TextDecoration.none,
                  ),
                ),
                const SizedBox(height: 18.0),
                prism.PressSurface(
                  fill: buttonFill,
                  shape: prism.AppShape.full,
                  padding: const EdgeInsets.symmetric(vertical: 12.0),
                  onPressed: () {
                    HapticFeedback.selectionClick();
                    Navigator.of(sheetContext).pop();
                  },
                  child: Center(
                    child: Text(
                      '好的',
                      style: prism.AppTextStyle.subheadline
                          .of(sheetContext, emphasized: true)
                          .copyWith(color: foreground),
                    ),
                  ),
                ),
              ],
            ),
          );
        },
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final double bottomPad = widget.embeddedInTab
        ? LunaFloatingNavigationDock.insetOf(context) -
              MediaQuery.paddingOf(context).bottom +
              16.0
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
        return <Widget>[
          LunaSurface(
            borderRadius: prism.AppCorner.xl,
            child: Column(
              children: <Widget>[
                ValueListenableBuilder<String>(
                  valueListenable: LunaUserProfile.nickname,
                  builder: (_, String nickname, _) => LunaSettingsRow(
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
                  verticalPadding: 9.0,
                  onTap: null,
                  trailing: SizedBox(
                    width: 108.0,
                    child: ValueListenableBuilder<String>(
                      valueListenable: LunaUserProfile.gender,
                      builder: (BuildContext context, String gender, _) {
                        return LunaPrismSegmentedControl<String>(
                          key: SettingsScreen.genderKey,
                          segments: const <(String, String)>[
                            ('男', '男'),
                            ('女', '女'),
                          ],
                          value: gender,
                          allowDeselect: true,
                          height: 36.0,
                          inset: 3.0,
                          onChanged: (String next) =>
                              _toggleGender(context, next),
                        );
                      },
                    ),
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 16.0),
          ValueListenableBuilder(
            valueListenable: LunaRustBridge.personaLibrary,
            builder: (_, library, _) {
              final CharacterCardDto activeCard =
                  LunaRustBridge.activeCharacterCard;
              final bool singleRole = library.cards.length <= 1;
              return ValueListenableBuilder<ProviderConfigDto>(
                valueListenable: LunaRustBridge.textModelFor(activeCard.id),
                builder: (_, textCfg, _) => _settingsCapsule(
                  LunaSettingsRow(
                    rowKey: SettingsScreen.modelEntryKey,
                    icon: (color) =>
                        LunaGlyph.customize(size: 20, color: color),
                    title: '模型与 API',
                    trailingText: singleRole
                        ? (textCfg.primaryModel.isEmpty
                              ? '未配置'
                              : textCfg.primaryModel)
                        : '各角色独立',
                    wrapValue: singleRole && textCfg.primaryModel.isNotEmpty,
                    highlightValue:
                        singleRole && textCfg.primaryModel.isNotEmpty,
                    onTap: () => _pushScreen(
                      singleRole
                          ? CustomizeScreen(cardId: activeCard.id)
                          : const ModelCollectionScreen(),
                    ),
                  ),
                ),
              );
            },
          ),
          const SizedBox(height: 16.0),
          LunaSurface(
            borderRadius: prism.AppCorner.xl,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                ValueListenableBuilder(
                  valueListenable: LunaRustBridge.personaLibrary,
                  builder: (_, library, _) => LunaSettingsRow(
                    rowKey: SettingsScreen.personaEntryKey,
                    icon: (color) => LunaGlyph.persona(size: 20, color: color),
                    title: '我的角色',
                    trailingText: '${library.cards.length} 位',
                    onTap: () => _pushScreen(const PersonaCollectionScreen()),
                  ),
                ),
                const LunaGlassCardDivider(indent: 52.0),
                LunaSettingsRow(
                  rowKey: SettingsScreen.memoryEntryKey,
                  icon: (color) => LunaGlyph.memory(size: 20, color: color),
                  title: '记忆集',
                  onTap: () => _pushScreen(const MemoryCollectionScreen()),
                ),
                const LunaGlassCardDivider(indent: 52.0),
                ListenableBuilder(
                  listenable: LunaStickerLibrary.ai.changes,
                  builder: (_, _) => LunaSettingsRow(
                    rowKey: SettingsScreen.stickerEntryKey,
                    icon: (color) => LunaGlyph.sticker(size: 20, color: color),
                    title: '角色表情',
                    trailingText: '${LunaStickerLibrary.ai.items.length} 张',
                    onTap: () =>
                        _pushScreen(const LunaStickerLibraryScreen(ai: true)),
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 16.0),
          _settingsCapsule(
            LunaSettingsRow(
              rowKey: SettingsScreen.appearanceEntryKey,
              icon: (color) => LunaGlyph.appearance(size: 20.0, color: color),
              title: '主题',
              onTap: () => _pushScreen(const AppearanceScreen()),
            ),
          ),
          const SizedBox(height: 16.0),
          ListenableBuilder(
            listenable: Listenable.merge([
              LunaRustBridge.proactiveConfigs,
              LunaGroupBridge.enabledProactiveGroups,
            ]),
            builder: (_, _) {
              final groups = LunaGroupBridge.enabledProactiveGroups.value;
              final count =
                  LunaRustBridge.proactiveConfigs.value
                      .where((config) => config.enabled)
                      .length +
                  (groups?.length ?? 0);
              return _settingsCapsule(
                LunaSettingsRow(
                  rowKey: SettingsScreen.specialEntryKey,
                  icon: (color) => LunaGlyph.proactive(color: color),
                  title: '主动消息',
                  trailingText:
                      groups == null && LunaRustBridge.hasMemoryStorage
                      ? null
                      : count > 0
                      ? '已开启 $count 个'
                      : '已关闭',
                  highlightValue: count > 0,
                  onTap: () => _pushScreen(const ProactiveSettingsScreen()),
                ),
              );
            },
          ),
          const SizedBox(height: 16.0),
          LunaSurface(
            borderRadius: prism.AppCorner.xl,
            rimIntensity: 0.56,
            frostStrength: 0.40,
            rimAngleRad: -0.98,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Builder(
                  builder: (anchor) => LunaSettingsRow(
                    icon: (color) => LunaGlyph.upArrow(color: color, size: 20),
                    title: '备份与恢复',
                    rowKey: const Key('luna_settings_transfer'),
                    trailingText: _transferring ? '处理中…' : null,
                    onTap: _transferring ? null : () => _transfer(anchor),
                  ),
                ),
                const LunaGlassCardDivider(indent: 52.0),
                LunaSettingsRow(
                  rowKey: const Key('luna_settings_update'),
                  icon: (color) =>
                      LunaGlyph.systemUpdate(color: color, size: 20),
                  title: '检查更新',
                  trailingText: _checking ? '检查中…' : null,
                  onTap: _checkUpdate,
                ),
                const LunaGlassCardDivider(indent: 52.0),
                LunaSettingsRow(
                  rowKey: const Key('luna_settings_diagnostics'),
                  icon: (color) => LunaGlyph.receipt(color: color, size: 20),
                  title: '全局日志',
                  onTap: () => _pushScreen(const LunaDiagnosticsScreen()),
                ),
                const LunaGlassCardDivider(indent: 52.0),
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

Widget _settingsCapsule(LunaSettingsRow row) => LunaSurface(
  borderRadius: prism.AppCorner.xl,
  rimIntensity: 0.60,
  frostStrength: 0.40,
  rimAngleRad: 0.64,
  child: row,
);

class _LunaNicknameEditSheet extends StatefulWidget {
  const _LunaNicknameEditSheet({required this.initialText});

  final String initialText;

  @override
  State<_LunaNicknameEditSheet> createState() => _LunaNicknameEditSheetState();
}

class _LunaNicknameEditSheetState extends State<_LunaNicknameEditSheet> {
  late final TextEditingController _controller = TextEditingController(
    text: widget.initialText,
  );

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final bool isLiquid =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.liquidGlass;
    final Color ink = isLiquid
        ? LunaBackdropStyle.glassForegroundOf(context)
        : scheme.onSurface;
    final Color fieldFill = isLiquid
        ? ink.withValues(alpha: 0.10)
        : prism.SurfaceLevel.card.colorOf(scheme);
    final Color cancelFill = isLiquid
        ? ink.withValues(alpha: 0.11)
        : scheme.surfaceContainerHigh;
    final Color accent = scheme.primary;
    final Color onAccent = scheme.onPrimary;

    return LunaPrismSheetContent(
      padding: const EdgeInsets.fromLTRB(22.0, 14.0, 22.0, 18.0),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Semantics(
            header: true,
            child: Text(
              '用户昵称',
              style: prism.AppTextStyle.headline
                  .of(context)
                  .copyWith(color: ink),
            ),
          ),
          const SizedBox(height: 14.0),
          TextField(
            key: const Key('luna_user_nickname_edit'),
            controller: _controller,
            autofocus: true,
            contextMenuBuilder: buildLunaTextMenu,
            keyboardType: TextInputType.text,
            textInputAction: TextInputAction.done,
            minLines: 1,
            maxLines: 1,
            inputFormatters: <TextInputFormatter>[
              LengthLimitingTextInputFormatter(32),
            ],
            onChanged: (_) => setState(() {}),
            onSubmitted: (String value) {
              final trimmed = value.trim();
              if (trimmed.isNotEmpty) Navigator.of(context).pop(trimmed);
            },
            style: TextStyle(color: ink, fontSize: 15.5, height: 1.4),
            decoration: InputDecoration(
              isDense: true,
              filled: true,
              fillColor: fieldFill,
              hintText: '输入昵称',
              hintStyle: TextStyle(
                color: ink.withValues(alpha: 0.45),
                fontSize: 15.0,
              ),
              border: OutlineInputBorder(
                borderSide: BorderSide.none,
                borderRadius: BorderRadius.circular(16.0),
              ),
              contentPadding: const EdgeInsets.symmetric(
                horizontal: 14.0,
                vertical: 12.0,
              ),
            ),
          ),
          const SizedBox(height: 16.0),
          Row(
            children: <Widget>[
              Expanded(
                child: prism.PressSurface(
                  fill: cancelFill,
                  shape: prism.AppShape.full,
                  padding: const EdgeInsets.symmetric(vertical: 12.0),
                  onPressed: () {
                    HapticFeedback.selectionClick();
                    Navigator.of(context).pop();
                  },
                  child: Center(
                    child: Text(
                      '取消',
                      style: prism.AppTextStyle.subheadline
                          .of(context, emphasized: true)
                          .copyWith(color: ink),
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 10.0),
              Expanded(
                child: prism.PressSurface(
                  fill: _controller.text.trim().isEmpty
                      ? cancelFill
                      : accent,
                  shape: prism.AppShape.full,
                  inert: _controller.text.trim().isEmpty,
                  showsHover: _controller.text.trim().isNotEmpty,
                  padding: const EdgeInsets.symmetric(vertical: 12.0),
                  onPressed: _controller.text.trim().isEmpty
                      ? null
                      : () {
                          HapticFeedback.selectionClick();
                          Navigator.of(context).pop(_controller.text.trim());
                        },
                  child: Center(
                    child: Text(
                      '保存',
                      style: prism.AppTextStyle.subheadline
                          .of(context, emphasized: true)
                          .copyWith(
                            color: _controller.text.trim().isEmpty
                                ? ink.withValues(alpha: 0.45)
                                : onAccent,
                          ),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
