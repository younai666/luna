import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/screens/appearance/message_preview.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_secure_vault.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_monet.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_color_palette.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_wallpaper_availability.dart';
import 'package:prism_ui/icons/icons.dart' as prism_icons;
import 'package:luna/theme/luna_prism.dart' as prism;

part 'appearance/colors.dart';
part 'appearance/modes.dart';
part 'appearance/preview.dart';

typedef _Swatch = ({int argb, String label});

const _accentSwatches = <_Swatch>[
  (argb: 0xFFF973A8, label: '樱花粉'),
  (argb: 0xFFFF8A65, label: '珊瑚橙'),
  (argb: 0xFFF6C15B, label: '琥珀金'),
  (argb: 0xFF4FD1C5, label: '薄荷绿'),
  (argb: 0xFF5BB8FF, label: '天空蓝'),
  (argb: 0xFFB388FF, label: '薰衣草紫'),
  (argb: 0xFFFFFFFF, label: '纯白'),
];

const _backgroundSwatches = <_Swatch>[
  (argb: LunaColors.warmIvoryArgb, label: '暖象牙白'),
  (argb: LunaColors.defaultBackgroundArgb, label: '深色'),
];

const _bubbleSwatches = <_Swatch>[
  (argb: LunaColors.defaultUserBubbleArgb, label: '紫色'),
  (argb: 0xFF793043, label: '深酒红色'),
  (argb: LunaColors.defaultAiBubbleArgb, label: '深灰色'),
];

const _colorStyleChoices = <LunaOptionChoice<prism.ColorStyle>>[
  LunaOptionChoice<prism.ColorStyle>(value: prism.ColorStyle.vivid, label: '鲜明'),
  LunaOptionChoice<prism.ColorStyle>(
    value: prism.ColorStyle.tinted,
    label: '轻染',
  ),
  LunaOptionChoice<prism.ColorStyle>(value: prism.ColorStyle.soft, label: '柔和'),
  LunaOptionChoice<prism.ColorStyle>(
    value: prism.ColorStyle.monochrome,
    label: '单色',
  ),
];

enum _ColorField {
  accent('强调色', LunaCustomColorBit.accent, _accentSwatches),
  chatBackground('聊天背景', LunaCustomColorBit.chatBg, _backgroundSwatches),
  homeBackground('主页背景', LunaCustomColorBit.homeBg, _backgroundSwatches),
  userBubble('我的气泡', LunaCustomColorBit.userBubble, _bubbleSwatches),
  aiBubble('AI 气泡', LunaCustomColorBit.aiBubble, _bubbleSwatches);

  const _ColorField(this.title, this.customBit, this.swatches);

  final String title;
  final int customBit;
  final List<_Swatch> swatches;

  Color resolvedColorOf(LunaResolvedTheme resolved) => switch (this) {
    accent => resolved.accentColor,
    chatBackground => resolved.chatBackgroundColor,
    homeBackground => resolved.homeBackgroundColor,
    userBubble => resolved.userBubbleColor,
    aiBubble => resolved.aiBubbleColor,
  };

  AppearanceConfigDto withCustomColor(AppearanceConfigDto config, int color) {
    final int nextMask = config.customColorMask | customBit;
    return switch (this) {
      accent => config.copyWith(accentColor: color, customColorMask: nextMask),
      chatBackground => config.copyWith(
        chatBgColor: color,
        chatBgImagePath: '',
        chatWallpaperSeed: 0,
        customColorMask: nextMask,
      ),
      homeBackground => config.copyWith(
        settingsBgColor: color,
        settingsBgImagePath: '',
        homeWallpaperSeed: 0,
        customColorMask: nextMask,
      ),
      userBubble => config.copyWith(
        userBubbleColor: color,
        customColorMask: nextMask,
      ),
      aiBubble => config.copyWith(
        aiBubbleColor: color,
        customColorMask: nextMask,
      ),
    };
  }

  AppearanceConfigDto withoutCustomOverride(AppearanceConfigDto config) =>
      config.copyWith(customColorMask: config.customColorMask & ~customBit);
}

class AppearanceScreen extends StatefulWidget {
  const AppearanceScreen({super.key});

  static const Key screenKey = Key('luna_appearance_screen');
  static const Key backButtonKey = Key('luna_appearance_back');
  static const Key resetButtonKey = Key('luna_appearance_reset');
  static const Key chatBgImageButtonKey = Key('luna_appearance_chat_bg_img');
  static const Key homeBgImageButtonKey = Key('luna_appearance_home_bg_img');

  static const Key themeModeSystemKey = Key('luna_theme_mode_system');
  static const Key themeModeLightKey = Key('luna_theme_mode_light');
  static const Key themeModeDarkKey = Key('luna_theme_mode_dark');
  static const Key pureBlackSwitchKey = Key('luna_theme_pure_black');
  static const Key surfaceStandardKey = Key('luna_surface_style_standard');
  static const Key surfaceLiquidGlassKey = Key(
    'luna_surface_style_liquid_glass',
  );
  static const Key messageSizeKey = Key('luna_theme_message_size');
  static const Key monetSwitchKey = Key('luna_theme_monet_switch');
  static const Key colorStyleButtonKey = Key('luna_theme_color_style');

  @override
  State<AppearanceScreen> createState() => _AppearanceScreenState();
}

class _AppearanceScreenState extends State<AppearanceScreen> {
  final ScrollController _scrollController = ScrollController();
  late final Listenable _stateListenable = Listenable.merge(<Listenable>[
    LunaRustBridge.appearanceConfig,
    LunaMonetService.systemAccent,
  ]);
  ({_ColorField field, Color color})? _draft;

  int? _draftMessageSize;

  AppearanceConfigDto get _saved => LunaRustBridge.appearanceConfig.value;

  @override
  void dispose() {
    dismissLunaToast();
    _scrollController.dispose();
    super.dispose();
  }

  Future<bool> _save(AppearanceConfigDto next) async {
    if (next == _saved) return true;
    HapticFeedback.selectionClick();
    try {
      await LunaRustBridge.updateAppearance(next);
      return true;
    } catch (_) {
      if (mounted) showLunaToast(context, '无法保存主题', isError: true);
      return false;
    }
  }

  Future<void> _openPalette(
    BuildContext anchor,
    _ColorField field,
    LunaResolvedTheme resolved,
  ) async {
    final Color initialColor = Color(
      field.resolvedColorOf(resolved).toARGB32() | 0xFF000000,
    );
    final Color? backdrop = LunaBackdropStyle.solidColorOf(anchor);
    HapticFeedback.selectionClick();
    setState(() => _draft = (field: field, color: initialColor));
    final Color? color = await showLunaColorPalette(
      anchor,
      initialColor: initialColor,
      backdrop: backdrop,
      editsBackdrop: field == _ColorField.homeBackground,
      onPreview: (Color next) {
        if (mounted) setState(() => _draft = (field: field, color: next));
      },
    );
    if (!mounted) return;
    setState(() => _draft = null);
    if (color != null) {
      await _save(field.withCustomColor(_saved, color.toARGB32()));
    }
  }

  Future<void> _pickBackgroundImage({required bool isChat}) async {
    HapticFeedback.selectionClick();
    final String slot = isChat ? 'chat' : 'settings';
    try {
      final picked = await LunaPhotoPicker.pickPhoto();
      if (picked == null || !mounted) return;
      final String path = await LunaSecureVault.persistBackgroundImage(
        sourcePath: picked.path,
        slot: slot,
      );
      if (!mounted) {
        await LunaSecureVault.clearBackgroundImage(slot, onlyPath: path);
        return;
      }
      final AppearanceConfigDto current = _saved;
      final String previous = isChat
          ? current.chatBgImagePath
          : current.settingsBgImagePath;
      final int clearedBgBit = isChat
          ? LunaCustomColorBit.chatBg
          : LunaCustomColorBit.homeBg;
      final bool saved = await _save(
        current.copyWith(
          chatBgImagePath: isChat ? path : null,
          settingsBgImagePath: isChat ? null : path,
          chatWallpaperSeed: isChat ? 0 : null,
          homeWallpaperSeed: isChat ? null : 0,
          customColorMask: current.customColorMask & ~clearedBgBit,
        ),
      );
      final String unused = saved ? previous : path;
      if (unused.isNotEmpty &&
          (!saved || unused != path) &&
          (!isChat || !LunaRustBridge.isChatBackgroundPathInUse(unused))) {
        await LunaSecureVault.clearBackgroundImage(slot, onlyPath: unused);
      }
      if (saved && mounted) {
        showLunaToast(context, isChat ? '已更新聊天背景' : '已更新主页背景');
        unawaited(_extractAndApplyWallpaperSeed(isChat: isChat, path: path));
      }
    } on PlatformException {
      if (mounted) showLunaToast(context, '无法修改背景', isError: true);
    }
  }

  Future<void> _extractAndApplyWallpaperSeed({
    required bool isChat,
    required String path,
  }) async {
    final int extractedSeed = await LunaMonetService.extractWallpaperSeed(path);
    if (!mounted || extractedSeed == 0) return;
    final AppearanceConfigDto latest = _saved;
    final String activePath = isChat
        ? latest.chatBgImagePath
        : latest.settingsBgImagePath;
    if (activePath != path) return;
    await _save(
      latest.copyWith(
        chatWallpaperSeed: isChat ? extractedSeed : null,
        homeWallpaperSeed: isChat ? null : extractedSeed,
      ),
    );
  }

  Future<void> _clearBackgroundImage({required bool isChat}) async {
    final AppearanceConfigDto current = _saved;
    final String path = isChat
        ? current.chatBgImagePath
        : current.settingsBgImagePath;
    if (path.isEmpty) return;
    final bool saved = await _save(
      current.copyWith(
        chatBgImagePath: isChat ? '' : null,
        settingsBgImagePath: isChat ? null : '',
        chatWallpaperSeed: isChat ? 0 : null,
        homeWallpaperSeed: isChat ? null : 0,
      ),
    );
    if (!saved) return;
    try {
      if (!isChat || !LunaRustBridge.isChatBackgroundPathInUse(path)) {
        await LunaSecureVault.clearBackgroundImage(
          isChat ? 'chat' : 'settings',
          onlyPath: path,
        );
      }
    } on PlatformException {
      if (mounted) showLunaToast(context, '无法移除背景图片', isError: true);
    }
  }

  Future<void> _resetDefaults() async {
    final AppearanceConfigDto current = _saved;
    if (!await _save(lunaDefaultAppearance)) return;
    try {
      for (final (slot, path) in [
        ('chat', current.chatBgImagePath),
        ('settings', current.settingsBgImagePath),
      ]) {
        if (path.isNotEmpty &&
            (slot != 'chat' ||
                !LunaRustBridge.isChatBackgroundPathInUse(path))) {
          await LunaSecureVault.clearBackgroundImage(slot, onlyPath: path);
        }
      }
      if (mounted) showLunaToast(context, '已恢复默认主题');
    } on PlatformException {
      if (mounted) showLunaToast(context, '无法移除背景图片', isError: true);
    }
  }

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safe = MediaQuery.paddingOf(context);
    final Brightness platformBrightness = MediaQuery.platformBrightnessOf(
      context,
    );
    return AnimatedBuilder(
      animation: _stateListenable,
      builder: (BuildContext context, _) {
        final AppearanceConfigDto saved = _saved;
        final draft = _draft;
        final preview = _draftMessageSize == null
            ? saved
            : saved.copyWith(messageFontSize: _draftMessageSize);
        final AppearanceConfigDto config = draft == null
            ? preview
            : draft.field.withCustomColor(preview, draft.color.toARGB32());
        final LunaResolvedTheme resolved = LunaThemeResolver.resolve(
          config,
          platformBrightness: platformBrightness,
          systemAccent: LunaMonetService.systemAccent.value,
        );
        final LunaResolvedTheme chatResolved = LunaThemeResolver.resolve(
          config,
          platformBrightness: platformBrightness,
          systemAccent: LunaMonetService.systemAccent.value,
          preferChatWallpaper: true,
        );
        final bool showPureBlackRow = resolved.themeMode != ThemeMode.light;

        return Scaffold(
          key: AppearanceScreen.screenKey,
          backgroundColor: resolved.homeBackgroundColor,
          body: LunaPageBackdrop(
            isChat: false,
            adaptiveGlass: true,
            preview: draft == null ? null : config,
            child: Stack(
              children: <Widget>[
                Positioned.fill(
                  top: safe.top + 68,
                  child: Column(
                    children: <Widget>[
                      Padding(
                        padding: const EdgeInsets.fromLTRB(16, 2, 16, 10),
                        child: _ThemeLivePreview(
                          config: config,
                          resolved: resolved,
                          chatResolved: chatResolved,
                          showHomeBackground:
                              draft?.field == _ColorField.homeBackground,
                        ),
                      ),
                      Expanded(
                        child: LiquidGlassTransformScope(
                          repaint: _scrollController,
                          child: ListView(
                            controller: _scrollController,
                            physics: const BouncingScrollPhysics(
                              parent: AlwaysScrollableScrollPhysics(),
                            ),
                            padding: EdgeInsets.fromLTRB(
                              16,
                              2,
                              16,
                              safe.bottom + 24,
                            ),
                            children: <Widget>[
                              _ThemeModeGrid(
                                selected: resolved.themeMode,
                                seedColor: resolved.seedColor,
                                colorStyle: resolved.colorStyle,
                                pureBlack: resolved.pureBlack,
                                onSelected: (ThemeMode mode) {
                                  int nextMask = saved.customColorMask;
                                  if (saved.settingsBgImagePath.isEmpty) {
                                    nextMask &= ~LunaCustomColorBit.homeBg;
                                  }
                                  if (saved.chatBgImagePath.isEmpty) {
                                    nextMask &= ~LunaCustomColorBit.chatBg;
                                  }
                                  _save(
                                    saved.copyWith(
                                      themeMode: lunaThemeModeKey(mode),
                                      customColorMask: nextMask,
                                    ),
                                  );
                                },
                              ),
                              _PrismCollapseSection(
                                visible: showPureBlackRow,
                                child: Padding(
                                  padding: const EdgeInsets.only(top: 10),
                                  child: LunaSurface(
                                    borderRadius: prism.AppCorner.xl,
                                    child: _ThemeToggleRow(
                                      switchKey:
                                          AppearanceScreen.pureBlackSwitchKey,
                                      glyph: LunaGlyphs.moon,
                                      title: '纯黑模式',
                                      value: config.pureBlack,
                                      onChanged: (bool value) {
                                        int nextMask = saved.customColorMask;
                                        if (value) {
                                          if (saved
                                              .settingsBgImagePath
                                              .isEmpty) {
                                            nextMask &=
                                                ~LunaCustomColorBit.homeBg;
                                          }
                                          if (saved.chatBgImagePath.isEmpty) {
                                            nextMask &=
                                                ~LunaCustomColorBit.chatBg;
                                          }
                                        }
                                        _save(
                                          saved.copyWith(
                                            pureBlack: value,
                                            customColorMask: nextMask,
                                          ),
                                        );
                                      },
                                    ),
                                  ),
                                ),
                              ),
                              const SizedBox(height: 12),
                              LunaSurface(
                                borderRadius: prism.AppCorner.xl,
                                rimAngleRad: -0.42,
                                child: Column(
                                  children: <Widget>[
                                    _ThemeToggleRow(
                                      switchKey:
                                          AppearanceScreen.monetSwitchKey,
                                      glyph: LunaGlyphs.droplet,
                                      title: '莫奈取色',
                                      sourceLabel: config.monetEnabled
                                          ? resolved.monetSourceLabel
                                          : null,
                                      badgeColor: config.monetEnabled
                                          ? resolved.seedColor
                                          : null,
                                      value: config.monetEnabled,
                                      onChanged: (bool value) => _save(
                                        saved.copyWith(monetEnabled: value),
                                      ),
                                    ),
                                    const LunaGlassCardDivider(),
                                    _ColorStyleRow(
                                      value: resolved.colorStyle,
                                      onSelected: (prism.ColorStyle style) =>
                                          _save(
                                            saved.copyWith(
                                              colorStyle: lunaColorStyleKey(
                                                style,
                                              ),
                                            ),
                                          ),
                                    ),
                                    const LunaGlassCardDivider(),
                                    _buildColorRow(
                                      _ColorField.accent,
                                      config,
                                      resolved,
                                    ),
                                  ],
                                ),
                              ),
                              const SizedBox(height: 12),
                              LunaSurface(
                                borderRadius: prism.AppCorner.xl,
                                rimAngleRad: 0.64,
                                child: Column(
                                  children: <Widget>[
                                    _buildColorRow(
                                      _ColorField.chatBackground,
                                      config,
                                      resolved,
                                    ),
                                    const LunaGlassCardDivider(),
                                    _buildColorRow(
                                      _ColorField.homeBackground,
                                      config,
                                      resolved,
                                    ),
                                    const LunaGlassCardDivider(),
                                    _MessageSizeRow(
                                      size: config.messageFontSize,
                                      onChanged: (value) => setState(() {
                                        _draftMessageSize = value;
                                      }),
                                      onEnd: (value) {
                                        setState(
                                          () => _draftMessageSize = null,
                                        );
                                        _save(
                                          _saved.copyWith(
                                            messageFontSize: value,
                                          ),
                                        );
                                      },
                                    ),
                                    const LunaGlassCardDivider(),
                                    _buildColorRow(
                                      _ColorField.userBubble,
                                      config,
                                      chatResolved,
                                    ),
                                    const LunaGlassCardDivider(),
                                    _buildColorRow(
                                      _ColorField.aiBubble,
                                      config,
                                      chatResolved,
                                    ),
                                  ],
                                ),
                              ),
                              const SizedBox(height: 12),
                              _SurfaceStyleRow(
                                selected: resolved.surfaceStyle,
                                onSelected: (LunaSurfaceStyle style) => _save(
                                  saved.copyWith(
                                    surfaceStyle: lunaSurfaceStyleKey(style),
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
                Positioned(
                  left: 0,
                  right: 0,
                  top: 0,
                  child: LunaGlassPageHeader(
                    title: '主题',
                    backButtonKey: AppearanceScreen.backButtonKey,
                    backRimAngleRad: -0.32,
                    onBack: () => Navigator.of(context).maybePop(),
                    trailing: LiquidGlassCircleButton(
                      key: AppearanceScreen.resetButtonKey,
                      rimIntensity: 0.66,
                      rimAngleRad: 0.54,
                      semanticsLabel: '恢复默认主题',
                      onTap: _resetDefaults,
                      child: Builder(
                        builder: (BuildContext context) => LunaGlyph.refresh(
                          color: LunaBackdropStyle.glassForegroundOf(context),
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
    );
  }

  Widget _buildColorRow(
    _ColorField field,
    AppearanceConfigDto config,
    LunaResolvedTheme resolved,
  ) {
    final String? path = switch (field) {
      _ColorField.chatBackground => config.chatBgImagePath,
      _ColorField.homeBackground => config.settingsBgImagePath,
      _ => null,
    };
    final bool isChat = field == _ColorField.chatBackground;
    final bool isCustom = config.isCustomColor(field.customBit);
    final int displayColor = field.resolvedColorOf(resolved).toARGB32();
    final String? followLabel = isCustom
        ? (field == _ColorField.chatBackground ||
                  field == _ColorField.homeBackground
              ? '跟随主题'
              : config.monetEnabled
              ? '跟随莫奈'
              : '恢复自动')
        : null;

    Widget row(bool hasImage) => _ThemeColorRow(
      field: field,
      selectedColor: displayColor,
      isCustomOverride: isCustom,
      hasImage: hasImage,
      previewing: _draft?.field == field,
      followLabel: followLabel,
      onFollowAuto: isCustom
          ? () => _save(field.withoutCustomOverride(_saved))
          : null,
      imageButtonKey: path == null
          ? null
          : isChat
          ? AppearanceScreen.chatBgImageButtonKey
          : AppearanceScreen.homeBgImageButtonKey,
      onPickImage: path == null
          ? null
          : () => _pickBackgroundImage(isChat: isChat),
      onClearImage: path == null
          ? null
          : () => _clearBackgroundImage(isChat: isChat),
      onSwatch: (int color) => _save(field.withCustomColor(_saved, color)),
      onPalette: (BuildContext anchor) => _openPalette(anchor, field, resolved),
    );

    return path == null
        ? row(false)
        : LunaWallpaperAvailability(
            path: path,
            builder: (_, String? existingPath) => row(existingPath != null),
          );
  }
}

class _PrismCollapseSection extends StatefulWidget {
  const _PrismCollapseSection({required this.visible, required this.child});

  final bool visible;
  final Widget child;

  @override
  State<_PrismCollapseSection> createState() => _PrismCollapseSectionState();
}

class _PrismCollapseSectionState extends State<_PrismCollapseSection>
    with SingleTickerProviderStateMixin {
  late final AnimationController _controller;
  late final CurvedAnimation _curve;
  late Widget _presentedChild;
  late bool _includeChild;

  @override
  void initState() {
    super.initState();
    _presentedChild = widget.child;
    _includeChild = widget.visible;
    _controller = AnimationController(
      vsync: this,
      value: widget.visible ? 1.0 : 0.0,
      duration: prism.commonDuration,
      reverseDuration: prism.commonDuration,
    )..addStatusListener(_handleStatus);
    _curve = CurvedAnimation(
      parent: _controller,
      curve: prism.Easing.standardDecelerate,
      reverseCurve: const FlippedCurve(prism.Easing.standardAccelerate),
    );
  }

  @override
  void didUpdateWidget(covariant _PrismCollapseSection oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.visible == oldWidget.visible) {
      if (widget.visible) _presentedChild = widget.child;
      return;
    }
    final bool disableMotion = MediaQuery.disableAnimationsOf(context);
    if (widget.visible) {
      _presentedChild = widget.child;
      _includeChild = true;
      if (disableMotion) {
        _controller.value = 1.0;
      } else {
        _controller.forward();
      }
      return;
    }
    if (disableMotion || _controller.isDismissed) {
      _controller.value = 0.0;
      _includeChild = false;
      return;
    }
    _controller.reverse();
  }

  void _handleStatus(AnimationStatus status) {
    if (status == AnimationStatus.dismissed &&
        !widget.visible &&
        _includeChild) {
      setState(() => _includeChild = false);
    }
  }

  @override
  void dispose() {
    _controller.removeStatusListener(_handleStatus);
    _curve.dispose();
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final Widget content = _includeChild
        ? AnimatedBuilder(
            animation: _curve,
            builder: (_, Widget? child) => ClipRect(
              clipBehavior: _controller.isCompleted ? Clip.none : Clip.hardEdge,
              child: Align(
                alignment: Alignment.topCenter,
                heightFactor: _curve.value.clamp(0.0, 1.0),
                child: child,
              ),
            ),
            child: FadeTransition(
              opacity: _curve,
              child: SlideTransition(
                position: _curve.drive(
                  Tween<Offset>(
                    begin: const Offset(0, -0.18),
                    end: Offset.zero,
                  ),
                ),
                child: _presentedChild,
              ),
            ),
          )
        : const SizedBox.shrink();
    return ExcludeSemantics(
      excluding: !widget.visible,
      child: ExcludeFocus(
        excluding: !widget.visible,
        child: IgnorePointer(ignoring: !widget.visible, child: content),
      ),
    );
  }
}
