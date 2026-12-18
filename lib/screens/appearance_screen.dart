import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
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
      if (unused.isNotEmpty && (!saved || unused != path)) {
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
      await LunaSecureVault.clearBackgroundImage(
        isChat ? 'chat' : 'settings',
        onlyPath: path,
      );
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
        if (path.isNotEmpty) {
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
        final AppearanceConfigDto config = draft == null
            ? saved
            : draft.field.withCustomColor(saved, draft.color.toARGB32());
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

class _ThemeLivePreview extends StatelessWidget {
  const _ThemeLivePreview({
    required this.config,
    required this.resolved,
    required this.chatResolved,
    required this.showHomeBackground,
  });

  final AppearanceConfigDto config;
  final LunaResolvedTheme resolved;
  final LunaResolvedTheme chatResolved;
  final bool showHomeBackground;

  @override
  Widget build(BuildContext context) {
    final Duration motion = context.motionDuration(prism.midDuration);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final bool isLiquid = resolved.isLiquidGlass;

    return LunaSurface(
      borderRadius: 26,
      rimAngleRad: 0.26,
      padding: const EdgeInsets.all(10),
      child: prism.FadeThroughBox(
        alignment: Alignment.center,
        child: showHomeBackground
            ? SizedBox(
                key: const Key('luna_appearance_home_preview'),
                height: 124,
                child: Center(
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          LunaGlyph.appearance(
                            color: LunaBackdropStyle.glassForegroundOf(context),
                            size: 20,
                          ),
                          const SizedBox(width: 8),
                          Text(
                            '主页背景预览',
                            style: TextStyle(
                              fontSize: 15,
                              fontWeight: FontWeight.w600,
                              color: LunaBackdropStyle.glassForegroundOf(
                                context,
                              ),
                            ),
                          ),
                        ],
                      ),
                      const SizedBox(height: 10),
                      AnimatedContainer(
                        duration: motion,
                        curve: Curves.fastOutSlowIn,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 14,
                          vertical: 6,
                        ),
                        decoration: ShapeDecoration(
                          color: prism.SurfaceLevel.block.colorOf(scheme),
                          shape: prism.AppShape.full,
                        ),
                        child: prism.FadeBox(
                          child: Text(
                            '${resolved.monetSourceLabel} · ${lunaColorStyleLabel(resolved.colorStyle)}',
                            key: ValueKey<String>(
                              '${resolved.monetSourceLabel}_${resolved.colorStyle.name}',
                            ),
                            style: TextStyle(
                              fontSize: 12,
                              color: scheme.onSurfaceVariant,
                              fontWeight: FontWeight.w500,
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              )
            : ClipPath(
                key: const Key('luna_appearance_chat_preview_clip'),
                clipper: ShapeBorderClipper(shape: prism.AppShape.all(18)),
                child: LunaWallpaperAvailability.backdrop(
                  path: config.chatBgImagePath,
                  sampleOver: chatResolved.chatBackgroundColor,
                  builder: (context, existingPath, light) {
                    final Color chatColor = chatResolved.chatBackgroundColor;
                    final Brightness chatCanvasBrightness = existingPath != null
                        ? chatResolved.brightness
                        : (LunaColors.isLight(chatColor)
                              ? Brightness.light
                              : Brightness.dark);
                    final LunaResolvedTheme effectiveChat =
                        chatCanvasBrightness == chatResolved.brightness
                        ? chatResolved
                        : LunaThemeResolver.resolve(
                            config,
                            platformBrightness:
                                MediaQuery.platformBrightnessOf(context),
                            systemAccent: LunaMonetService.systemAccent.value,
                            preferChatWallpaper: true,
                            brightnessOverride: chatCanvasBrightness,
                          );
                    final prism.ColorScheme chatScheme =
                        effectiveChat.prismScheme;
                    final Color userFill = effectiveChat.userBubbleColor;
                    final Color aiFill = effectiveChat.aiBubbleColor;
                    final Color accent = effectiveChat.accentColor;
                    final Color inputFill = isLiquid
                        ? ((light?.light ?? LunaColors.isLight(chatColor))
                              ? const Color(0x99FFFFFF)
                              : const Color(0x5218181D))
                        : prism.SurfaceLevel.floatingOf(
                            chatScheme,
                          ).colorOf(chatScheme).withValues(
                            alpha: existingPath != null ? 0.88 : 1.0,
                          );
                    final Color inputText = existingPath != null && isLiquid
                        ? (light?.light == true
                                  ? LunaColors.ivoryForeground
                                  : LunaColors.pureWhite)
                              .withValues(alpha: 0.72)
                        : chatScheme.onSurfaceVariant;
                    final String placeholder = '发一条消息…';

                    return AnimatedContainer(
                      key: const Key('luna_appearance_chat_preview'),
                      duration: motion,
                      curve: Curves.fastOutSlowIn,
                      color: chatColor,
                      child: ConstrainedBox(
                        constraints: const BoxConstraints(minHeight: 112),
                        child: Stack(
                          fit: StackFit.passthrough,
                          children: <Widget>[
                            Positioned.fill(
                              child: prism.FadeBox(
                                child: existingPath != null
                                    ? Stack(
                                        key: ValueKey<String>(existingPath),
                                        fit: StackFit.expand,
                                        children: <Widget>[
                                          LunaCoverFileImage(
                                            path: existingPath,
                                          ),
                                          DecoratedBox(
                                            decoration: BoxDecoration(
                                              gradient: light!.scrim,
                                            ),
                                          ),
                                        ],
                                      )
                                    : const SizedBox.shrink(
                                        key: ValueKey<String>('no_preview_bg'),
                                      ),
                              ),
                            ),
                            Padding(
                              padding: const EdgeInsets.fromLTRB(
                                12,
                                12,
                                12,
                                10,
                              ),
                              child: Column(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  Align(
                                    alignment: Alignment.centerRight,
                                    child: _bubble(
                                      '晚风好温柔',
                                      userFill,
                                      isUser: true,
                                      duration: motion,
                                    ),
                                  ),
                                  const SizedBox(height: 8),
                                  Align(
                                    alignment: Alignment.centerLeft,
                                    child: _bubble(
                                      '一起出去走走？',
                                      aiFill,
                                      isUser: false,
                                      duration: motion,
                                    ),
                                  ),
                                  const SizedBox(height: 10),
                                  Row(
                                    children: <Widget>[
                                      Expanded(
                                        child: AnimatedContainer(
                                          duration: motion,
                                          curve: Curves.fastOutSlowIn,
                                          height: 40,
                                          padding: const EdgeInsets.symmetric(
                                            horizontal: 14,
                                          ),
                                          alignment: Alignment.centerLeft,
                                          decoration: ShapeDecoration(
                                            color: inputFill,
                                            shape: StadiumBorder(
                                              side: BorderSide(
                                                color: chatScheme.outlineVariant
                                                    .withValues(alpha: 0.35),
                                                width: 0.7,
                                              ),
                                            ),
                                          ),
                                          child: prism.FadeBox(
                                            alignment: Alignment.centerLeft,
                                            child: AnimatedDefaultTextStyle(
                                              key: ValueKey<String>(
                                                placeholder,
                                              ),
                                              duration: motion,
                                              curve: Curves.fastOutSlowIn,
                                              style: TextStyle(
                                                color: inputText,
                                                fontSize: 13,
                                              ),
                                              child: Text(
                                                placeholder,
                                                maxLines: 1,
                                                overflow: TextOverflow.ellipsis,
                                              ),
                                            ),
                                          ),
                                        ),
                                      ),
                                      const SizedBox(width: 8),
                                      LunaBackdropStyle(
                                        lightWallpaper: light?.light ?? false,
                                        solidColor: existingPath == null
                                            ? chatColor
                                            : null,
                                        child: LunaSendButtonFace(
                                          accent: accent,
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
                    );
                  },
                ),
              ),
      ),
    );
  }

  Widget _bubble(
    String text,
    Color fill, {
    required bool isUser,
    required Duration duration,
  }) => AnimatedContainer(
    key: Key(
      isUser ? 'luna_appearance_user_preview' : 'luna_appearance_ai_preview',
    ),
    duration: duration,
    curve: Curves.fastOutSlowIn,
    padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 7),
    decoration: BoxDecoration(
      color: fill,
      borderRadius: BorderRadius.circular(16),
      border: Border.all(
        color: LunaColors.bubbleBorder(fill, isUser: isUser),
        width: 0.6,
      ),
    ),
    child: AnimatedDefaultTextStyle(
      duration: duration,
      curve: Curves.fastOutSlowIn,
      style: TextStyle(color: LunaColors.onFill(fill), fontSize: 13.5),
      child: Text(text, maxLines: 1, overflow: TextOverflow.ellipsis),
    ),
  );
}

class _ThemeModeGrid extends StatelessWidget {
  const _ThemeModeGrid({
    required this.selected,
    required this.seedColor,
    required this.colorStyle,
    required this.pureBlack,
    required this.onSelected,
  });

  final ThemeMode selected;
  final Color seedColor;
  final prism.ColorStyle colorStyle;
  final bool pureBlack;
  final ValueChanged<ThemeMode> onSelected;

  @override
  Widget build(BuildContext context) {
    final prism.ColorScheme lightScheme = LunaThemeResolver.previewScheme(
      seedColor: seedColor,
      brightness: Brightness.light,
      style: colorStyle,
    );
    final prism.ColorScheme darkScheme = LunaThemeResolver.previewScheme(
      seedColor: seedColor,
      brightness: Brightness.dark,
      style: colorStyle,
      pureBlack: pureBlack,
    );
    final items = <(ThemeMode, String, Key, prism_icons.Glyph)>[
      (
        ThemeMode.system,
        '跟随系统',
        AppearanceScreen.themeModeSystemKey,
        LunaGlyphs.autoTheme,
      ),
      (
        ThemeMode.light,
        '浅色',
        AppearanceScreen.themeModeLightKey,
        LunaGlyphs.sun,
      ),
      (
        ThemeMode.dark,
        '深色',
        AppearanceScreen.themeModeDarkKey,
        LunaGlyphs.moon,
      ),
    ];
    return Row(
      children: <Widget>[
        for (int i = 0; i < items.length; i++) ...[
          if (i > 0) const SizedBox(width: 10),
          Expanded(
            child: _ThemeModeCard(
              key: items[i].$3,
              mode: items[i].$1,
              label: items[i].$2,
              glyph: items[i].$4,
              selected: selected == items[i].$1,
              lightScheme: lightScheme,
              darkScheme: darkScheme,
              onTap: () => onSelected(items[i].$1),
            ),
          ),
        ],
      ],
    );
  }
}

class _ThemeModeCard extends StatelessWidget {
  const _ThemeModeCard({
    super.key,
    required this.mode,
    required this.label,
    required this.glyph,
    required this.selected,
    required this.lightScheme,
    required this.darkScheme,
    required this.onTap,
  });

  final ThemeMode mode;
  final String label;
  final prism_icons.Glyph glyph;
  final bool selected;
  final prism.ColorScheme lightScheme;
  final prism.ColorScheme darkScheme;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final Duration motion = context.motionDuration(prism.midDuration);
    final prism.ColorScheme activeScheme = prism.Theme.of(context).colorScheme;
    final Color cardFill = LunaSurface.tonalFillOf(context);
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color activeTint = selected
        ? LunaColors.accentOnFill(activeScheme.primary, cardFill)
        : foreground;
    return LunaSurface(
      borderRadius: prism.AppCorner.lg,
      selected: selected,
      padding: const EdgeInsets.fromLTRB(7, 7, 7, 8),
      semanticsLabel: '主题模式 · $label',
      onTap: onTap,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          SizedBox(
            height: 46,
            width: double.infinity,
            child: ClipPath(
              clipper: ShapeBorderClipper(shape: prism.AppShape.all(12)),
              child: switch (mode) {
                ThemeMode.light => _MiniUiThumbnail(scheme: lightScheme),
                ThemeMode.dark => _MiniUiThumbnail(scheme: darkScheme),
                ThemeMode.system => Row(
                  children: <Widget>[
                    Expanded(child: _MiniUiThumbnail(scheme: lightScheme)),
                    Expanded(child: _MiniUiThumbnail(scheme: darkScheme)),
                  ],
                ),
              },
            ),
          ),
          const SizedBox(height: 8),
          Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: <Widget>[
              TweenAnimationBuilder<Color?>(
                duration: motion,
                curve: Curves.fastOutSlowIn,
                tween: ColorTween(end: activeTint),
                builder: (_, Color? animatedColor, _) => IconTheme(
                  data: IconThemeData(
                    size: 14,
                    color: animatedColor ?? activeTint,
                  ),
                  child: LunaAnimatedGlyph(
                    glyph: glyph,
                    filled: selected,
                  ),
                ),
              ),
              const SizedBox(width: 4),
              Flexible(
                child: AnimatedDefaultTextStyle(
                  duration: motion,
                  curve: Curves.fastOutSlowIn,
                  style: TextStyle(
                    fontSize: 12.5,
                    fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
                    color: activeTint,
                  ),
                  child: Text(
                    label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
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

class _MiniUiThumbnail extends StatelessWidget {
  const _MiniUiThumbnail({required this.scheme});

  final prism.ColorScheme scheme;

  @override
  Widget build(BuildContext context) {
    final Duration motion = context.motionDuration(prism.midDuration);
    return AnimatedContainer(
      duration: motion,
      curve: Curves.fastOutSlowIn,
      color: prism.SurfaceLevel.page.colorOf(scheme),
      child: Padding(
        padding: const EdgeInsets.all(6),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          mainAxisAlignment: MainAxisAlignment.spaceBetween,
          children: <Widget>[
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: <Widget>[
                AnimatedContainer(
                  duration: motion,
                  curve: Curves.fastOutSlowIn,
                  width: 24,
                  height: 9,
                  decoration: BoxDecoration(
                    color: scheme.primary,
                    borderRadius: BorderRadius.circular(5),
                  ),
                ),
              ],
            ),
            Row(
              mainAxisAlignment: MainAxisAlignment.start,
              children: <Widget>[
                AnimatedContainer(
                  duration: motion,
                  curve: Curves.fastOutSlowIn,
                  width: 30,
                  height: 9,
                  decoration: BoxDecoration(
                    color: prism.SurfaceLevel.card.colorOf(scheme),
                    borderRadius: BorderRadius.circular(5),
                  ),
                ),
              ],
            ),
            AnimatedContainer(
              duration: motion,
              curve: Curves.fastOutSlowIn,
              height: 10,
              decoration: BoxDecoration(
                color: prism.SurfaceLevel.floatingOf(scheme).colorOf(scheme),
                borderRadius: BorderRadius.circular(5),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _SurfaceStyleRow extends StatelessWidget {
  const _SurfaceStyleRow({
    required this.selected,
    required this.onSelected,
  });

  final LunaSurfaceStyle selected;
  final ValueChanged<LunaSurfaceStyle> onSelected;

  @override
  Widget build(BuildContext context) {
    return Row(
      children: <Widget>[
        Expanded(
          child: _SurfaceStyleCard(
            key: AppearanceScreen.surfaceStandardKey,
            title: '标准',
            selected: selected == LunaSurfaceStyle.standard,
            isLiquidGlass: false,
            onTap: () => onSelected(LunaSurfaceStyle.standard),
          ),
        ),
        const SizedBox(width: 10),
        Expanded(
          child: _SurfaceStyleCard(
            key: AppearanceScreen.surfaceLiquidGlassKey,
            title: '液态玻璃',
            selected: selected == LunaSurfaceStyle.liquidGlass,
            isLiquidGlass: true,
            onTap: () => onSelected(LunaSurfaceStyle.liquidGlass),
          ),
        ),
      ],
    );
  }
}

class _SurfaceStyleCard extends StatelessWidget {
  const _SurfaceStyleCard({
    super.key,
    required this.title,
    required this.selected,
    required this.isLiquidGlass,
    required this.onTap,
  });

  final String title;
  final bool selected;
  final bool isLiquidGlass;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final Duration motion = context.motionDuration(prism.midDuration);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color cardFill = LunaSurface.tonalFillOf(context);
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color selectedTint = LunaColors.accentOnFill(
      scheme.primary,
      cardFill,
    );
    return LunaSurface(
      borderRadius: prism.AppCorner.lg,
      selected: selected,
      padding: const EdgeInsets.fromLTRB(9, 9, 9, 9),
      semanticsLabel: '材质风格 · $title',
      onTap: onTap,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          SizedBox(
            height: 36,
            width: double.infinity,
            child: ClipPath(
              clipper: ShapeBorderClipper(shape: prism.AppShape.all(11)),
              child: isLiquidGlass
                  ? AnimatedContainer(
                      duration: motion,
                      curve: Curves.fastOutSlowIn,
                      decoration: BoxDecoration(
                        gradient: LinearGradient(
                          begin: Alignment.topLeft,
                          end: Alignment.bottomRight,
                          colors: <Color>[
                            scheme.primary.withValues(alpha: 0.36),
                            scheme.tertiary.withValues(alpha: 0.24),
                            prism.SurfaceLevel.card.colorOf(scheme),
                          ],
                        ),
                      ),
                      child: Center(
                        child: Container(
                          width: 60,
                          height: 18,
                          decoration: BoxDecoration(
                            color: Colors.white.withValues(alpha: 0.22),
                            borderRadius: BorderRadius.circular(9),
                            border: Border.all(
                              color: Colors.white.withValues(alpha: 0.55),
                              width: 1.0,
                            ),
                          ),
                        ),
                      ),
                    )
                  : AnimatedContainer(
                      duration: motion,
                      curve: Curves.fastOutSlowIn,
                      color: prism.SurfaceLevel.page.colorOf(scheme),
                      child: Center(
                        child: AnimatedContainer(
                          duration: motion,
                          curve: Curves.fastOutSlowIn,
                          width: 60,
                          height: 18,
                          decoration: ShapeDecoration(
                            color: scheme.primaryContainer,
                            shape: prism.AppShape.all(9),
                          ),
                        ),
                      ),
                    ),
            ),
          ),
          const SizedBox(height: 8),
          Row(
            children: <Widget>[
              Expanded(
                child: AnimatedDefaultTextStyle(
                  duration: motion,
                  curve: Curves.fastOutSlowIn,
                  style: TextStyle(
                    fontSize: 13.5,
                    fontWeight: FontWeight.w600,
                    color: selected ? selectedTint : foreground,
                  ),
                  child: Text(
                    title,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ),
              SizedBox(
                width: 18,
                height: 18,
                child: prism.FadeScaleBox(
                  child: selected
                      ? const prism.SelectionBadge(
                          key: ValueKey<bool>(true),
                          size: 18,
                          tonal: true,
                        )
                      : const SizedBox.shrink(key: ValueKey<bool>(false)),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _ThemeToggleRow extends StatelessWidget {
  const _ThemeToggleRow({
    required this.switchKey,
    required this.glyph,
    required this.title,
    required this.value,
    required this.onChanged,
    this.sourceLabel,
    this.badgeColor,
  });

  final Key switchKey;
  final prism_icons.Glyph glyph;
  final String title;
  final bool value;
  final ValueChanged<bool> onChanged;
  final String? sourceLabel;
  final Color? badgeColor;

  @override
  Widget build(BuildContext context) {
    final Duration motion = context.motionDuration(prism.midDuration);
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final bool hasSource = sourceLabel != null;
    return prism.PressSurface(
      fill: Colors.transparent,
      shape: prism.AppShape.xl,
      padding: const EdgeInsets.fromLTRB(16, 11, 12, 11),
      onPressed: () {
        HapticFeedback.selectionClick();
        onChanged(!value);
      },
      child: Row(
        children: <Widget>[
          LunaSmoothGlyphIcon(glyph, size: 20, color: foreground),
          const SizedBox(width: 12),
          Expanded(
            child: Text(
              title,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                color: foreground,
                fontSize: 15,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          AnimatedSize(
            duration: motion,
            curve: Curves.fastOutSlowIn,
            alignment: Alignment.centerRight,
            child: AnimatedOpacity(
              duration: motion,
              opacity: hasSource ? 1.0 : 0.0,
              child: hasSource
                  ? Padding(
                      padding: const EdgeInsets.only(right: 10),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          if (badgeColor != null) ...[
                            AnimatedContainer(
                              duration: motion,
                              curve: Curves.fastOutSlowIn,
                              width: 8,
                              height: 8,
                              decoration: BoxDecoration(
                                color: badgeColor,
                                shape: BoxShape.circle,
                                border: Border.all(
                                  color: foreground.withValues(alpha: 0.22),
                                  width: 0.6,
                                ),
                              ),
                            ),
                            const SizedBox(width: 5),
                          ],
                          prism.FadeBox(
                            child: Text(
                              sourceLabel!,
                              key: ValueKey<String>(sourceLabel!),
                              style: TextStyle(
                                color: foreground.withValues(alpha: 0.62),
                                fontSize: 12.5,
                                fontWeight: FontWeight.w500,
                              ),
                            ),
                          ),
                        ],
                      ),
                    )
                  : const SizedBox.shrink(),
            ),
          ),
          LunaPrismSwitch(
            key: switchKey,
            value: value,
            semanticLabel: title,
            onChanged: onChanged,
          ),
        ],
      ),
    );
  }
}

class _ColorStyleRow extends StatelessWidget {
  const _ColorStyleRow({required this.value, required this.onSelected});

  final prism.ColorStyle value;
  final ValueChanged<prism.ColorStyle> onSelected;

  @override
  Widget build(BuildContext context) {
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 10, 14, 10),
      child: Row(
        children: <Widget>[
          LunaSmoothGlyphIcon(
            LunaGlyphs.appearance,
            size: 20,
            color: foreground,
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Text(
              '色系风格',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                color: foreground,
                fontSize: 15,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          const SizedBox(width: 8),
          LunaPrismOptionButton<prism.ColorStyle>(
            buttonKey: AppearanceScreen.colorStyleButtonKey,
            value: value,
            choices: _colorStyleChoices,
            semanticsLabel: '色系风格',
            onSelected: onSelected,
          ),
        ],
      ),
    );
  }
}

class _ThemeColorRow extends StatelessWidget {
  const _ThemeColorRow({
    required this.field,
    required this.selectedColor,
    required this.isCustomOverride,
    required this.hasImage,
    required this.previewing,
    required this.onSwatch,
    this.followLabel,
    this.onFollowAuto,
    this.imageButtonKey,
    this.onPickImage,
    this.onClearImage,
    this.onPalette,
  });

  final _ColorField field;
  final int selectedColor;
  final bool isCustomOverride;
  final bool hasImage;
  final bool previewing;
  final String? followLabel;
  final VoidCallback? onFollowAuto;
  final Key? imageButtonKey;
  final VoidCallback? onPickImage;
  final VoidCallback? onClearImage;
  final ValueChanged<int> onSwatch;
  final ValueChanged<BuildContext>? onPalette;

  @override
  Widget build(BuildContext context) {
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color rowSurface = context.surfaceLevel.colorOf(scheme);
    final Color pillSurface = context.raisedSurfaceLevel.colorOf(scheme);
    final Color readableRing = LunaColors.accentOnFill(
      scheme.primary,
      rowSurface,
    );
    final Color readablePillAccent = LunaColors.accentOnFill(
      scheme.primary,
      pillSurface,
    );
    final bool customSelected =
        !hasImage &&
        isCustomOverride &&
        (previewing ||
            !field.swatches.any((swatch) => swatch.argb == selectedColor));
    final bool isBackground = imageButtonKey != null;
    final Widget glyph = switch (field) {
      _ColorField.accent => LunaGlyph.sparkleStar(size: 19, color: foreground),
      _ColorField.chatBackground || _ColorField.homeBackground =>
        LunaGlyph.photo(size: 19, color: foreground),
      _ => LunaGlyph.bubble(size: 19, color: foreground),
    };

    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 12, 12, 13),
      child: Material(
        type: MaterialType.transparency,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Row(
              children: <Widget>[
                glyph,
                const SizedBox(width: 10),
                Expanded(
                  child: Text(
                    field.title,
                    style: TextStyle(
                      color: foreground,
                      fontSize: 15,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
                AnimatedSize(
                  duration: context.motionDuration(prism.midDuration),
                  curve: Curves.fastOutSlowIn,
                  alignment: Alignment.centerRight,
                  child: prism.FadeScaleBox(
                    child: followLabel != null && onFollowAuto != null
                        ? Padding(
                            key: ValueKey<String>(followLabel!),
                            padding: const EdgeInsets.only(right: 6),
                            child: prism.PressSurface(
                              key: ValueKey('${field.name}_follow_auto'),
                              fill: scheme.primaryContainer,
                              shape: prism.AppShape.full,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 10,
                                vertical: 5,
                              ),
                              onPressed: onFollowAuto,
                              child: Text(
                                followLabel!,
                                style: TextStyle(
                                  color: scheme.onPrimaryContainer,
                                  fontSize: 12,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                            ),
                          )
                        : const SizedBox.shrink(
                            key: ValueKey<String>('no_follow_auto'),
                          ),
                  ),
                ),
                if (isBackground) ...[
                  AnimatedSize(
                    duration: context.motionDuration(prism.midDuration),
                    curve: Curves.fastOutSlowIn,
                    alignment: Alignment.centerRight,
                    child: prism.FadeScaleBox(
                      child: hasImage
                          ? Padding(
                              key: const ValueKey<bool>(true),
                              padding: const EdgeInsets.only(right: 6),
                              child: Semantics(
                                button: true,
                                label: '移除${field.title}图片',
                                child: prism.PressSurface(
                                  fill: context.raisedSurfaceLevel.colorOf(
                                    scheme,
                                  ),
                                  shape: const CircleBorder(),
                                  padding: const EdgeInsets.all(7),
                                  onPressed: onClearImage,
                                  child: LunaGlyph.trash(
                                    size: 16,
                                    color: foreground,
                                  ),
                                ),
                              ),
                            )
                          : const SizedBox.shrink(
                              key: ValueKey<bool>(false),
                            ),
                    ),
                  ),
                  prism.PressSurface(
                    key: imageButtonKey,
                    fill: pillSurface,
                    shape: prism.AppShape.full,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 11,
                      vertical: 6,
                    ),
                    onPressed: onPickImage,
                    child: prism.FadeBox(
                      child: Text(
                        hasImage ? '更换图片' : '相册图片',
                        key: ValueKey<bool>(hasImage),
                        style: TextStyle(
                          color: readablePillAccent,
                          fontSize: 12.5,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                  ),
                ],
              ],
            ),
            if (!isBackground) const SizedBox(height: 8),
            Wrap(
              spacing: isBackground ? 9 : 6,
              runSpacing: 6,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: <Widget>[
                for (final swatch in field.swatches)
                  _ColorChoice(
                    key: ValueKey('${field.name}_${swatch.argb}'),
                    label: '${field.title} · ${swatch.label}',
                    foreground: foreground,
                    ringColor: readableRing,
                    selected:
                        !hasImage &&
                        isCustomOverride &&
                        !previewing &&
                        selectedColor == swatch.argb,
                    fill: Color(swatch.argb),
                    onTap: () => onSwatch(swatch.argb),
                  ),
                if (onPalette != null)
                  Builder(
                    builder: (BuildContext anchor) => _ColorChoice(
                      key: ValueKey('${field.name}_custom'),
                      label: '自定义${field.title}颜色',
                      foreground: foreground,
                      ringColor: readableRing,
                      selected: customSelected,
                      fill: customSelected ? Color(selectedColor) : null,
                      icon: LunaGlyph.appearance(
                        size: 19,
                        color: customSelected
                            ? LunaColors.onFill(Color(selectedColor))
                            : foreground,
                      ),
                      onTap: () => onPalette!(anchor),
                    ),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _ColorChoice extends StatelessWidget {
  const _ColorChoice({
    super.key,
    required this.label,
    required this.foreground,
    required this.ringColor,
    required this.selected,
    required this.onTap,
    this.fill,
    this.icon,
  });

  final String label;
  final Color foreground;
  final Color ringColor;
  final bool selected;
  final VoidCallback onTap;
  final Color? fill;
  final Widget? icon;

  @override
  Widget build(BuildContext context) {
    final Duration motion = context.motionDuration(prism.midDuration);
    return Semantics(
      label: label,
      button: true,
      selected: selected,
      child: SizedBox.square(
        dimension: 38,
        child: Padding(
          padding: const EdgeInsets.all(2),
          child: prism.PressSurface(
            fill: Colors.transparent,
            shape: const CircleBorder(),
            side: BorderSide(
              color: selected ? ringColor : foreground.withValues(alpha: 0.28),
              width: selected ? 2.0 : 0.75,
            ),
            selected: selected,
            padding: const EdgeInsets.all(3),
            clipsChild: true,
            onPressed: onTap,
            child: AnimatedScale(
              duration: motion,
              curve: Curves.fastOutSlowIn,
              scale: selected ? 0.94 : 1.0,
              child: AnimatedContainer(
                duration: motion,
                curve: Curves.fastOutSlowIn,
                decoration: BoxDecoration(shape: BoxShape.circle, color: fill),
                child: Center(child: icon),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
