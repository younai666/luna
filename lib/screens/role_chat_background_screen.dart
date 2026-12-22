import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_secure_vault.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_monet.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/luna_color_palette.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_wallpaper_availability.dart';

const _roleBgSwatches = <({int argb, String label})>[
  (argb: LunaColors.warmIvoryArgb, label: '暖象牙白'),
  (argb: LunaColors.defaultBackgroundArgb, label: '深色'),
];

class RoleChatBackgroundScreen extends StatefulWidget {
  const RoleChatBackgroundScreen({super.key, required this.cardId});

  final String cardId;

  static const screenKey = Key('luna_role_chat_background');
  static const pickImageButtonKey = Key('luna_role_chat_bg_pick_image');
  static const resetButtonKey = Key('luna_role_chat_bg_reset');

  @override
  State<RoleChatBackgroundScreen> createState() =>
      _RoleChatBackgroundScreenState();
}

class _RoleChatBackgroundScreenState extends State<RoleChatBackgroundScreen> {
  final _scroll = ScrollController();
  late final _listenable = Listenable.merge(<Listenable>[
    LunaRustBridge.appearanceConfig,
    LunaRustBridge.roleChatBackgrounds,
    LunaMonetService.systemAccent,
  ]);
  int? _draftColor;
  bool _busy = false;

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  RoleChatBackgroundDto? get _current =>
      LunaRustBridge.roleChatBackgroundFor(widget.cardId);

  Future<bool> _save(RoleChatBackgroundDto? next) async {
    HapticFeedback.selectionClick();
    try {
      await LunaRustBridge.updateRoleChatBackground(widget.cardId, next);
      return true;
    } catch (_) {
      if (mounted) {
        showLunaToast(context, '无法保存聊天背景', isError: true);
      }
      return false;
    }
  }

  Future<void> _deleteIfUnused(String path) async {
    if (path.isEmpty || LunaRustBridge.isChatBackgroundPathInUse(path)) return;
    try {
      await LunaSecureVault.clearBackgroundImage('chat', onlyPath: path);
    } on PlatformException {
      if (mounted) {
        showLunaToast(context, '无法移除背景图片', isError: true);
      }
    }
  }

  Future<void> _pickImage() async {
    if (_busy) return;
    HapticFeedback.selectionClick();
    setState(() => _busy = true);
    try {
      final picked = await LunaPhotoPicker.pickPhoto();
      if (picked == null || !mounted) return;
      final path = await LunaSecureVault.persistBackgroundImage(
        sourcePath: picked.path,
        slot: 'chat',
      );
      if (!mounted) {
        await _deleteIfUnused(path);
        return;
      }
      final previous = _current?.chatBgImagePath ?? '';
      final saved = await _save(
        RoleChatBackgroundDto(
          chatBgColor: 0,
          chatBgImagePath: path,
          chatWallpaperSeed: 0,
        ),
      );
      final unused = saved ? previous : path;
      if (unused.isNotEmpty && (!saved || unused != path)) {
        await _deleteIfUnused(unused);
      }
      if (saved && mounted) {
        showLunaToast(context, '已更新聊天背景');
        unawaited(_extractAndApplySeed(path));
      }
    } on PlatformException {
      if (mounted) showLunaToast(context, '无法修改背景', isError: true);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _extractAndApplySeed(String path) async {
    final seed = await LunaMonetService.extractWallpaperSeed(path);
    if (!mounted || seed == 0) return;
    final latest = _current;
    if (latest == null || latest.chatBgImagePath != path) return;
    await _save(
      RoleChatBackgroundDto(
        chatBgColor: 0,
        chatBgImagePath: path,
        chatWallpaperSeed: seed,
      ),
    );
  }

  Future<void> _applySolidColor(int argb) async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      final previous = _current?.chatBgImagePath ?? '';
      final saved = await _save(
        RoleChatBackgroundDto(
          chatBgColor: argb | 0xFF000000,
          chatBgImagePath: '',
          chatWallpaperSeed: 0,
        ),
      );
      if (saved && previous.isNotEmpty) {
        await _deleteIfUnused(previous);
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _openPalette(
    BuildContext anchor,
    LunaResolvedTheme resolved,
  ) async {
    if (_busy) return;
    final initial = Color(
      resolved.chatBackgroundColor.toARGB32() | 0xFF000000,
    );
    final backdrop = LunaBackdropStyle.solidColorOf(anchor);
    HapticFeedback.selectionClick();
    setState(() => _draftColor = initial.toARGB32());
    final color = await showLunaColorPalette(
      anchor,
      initialColor: initial,
      backdrop: backdrop,
      editsBackdrop: false,
      onPreview: (next) {
        if (mounted) setState(() => _draftColor = next.toARGB32());
      },
    );
    if (!mounted) return;
    setState(() => _draftColor = null);
    if (color != null) {
      await _applySolidColor(color.toARGB32());
    }
  }

  Future<void> _clearToDefault() async {
    if (_busy || _current == null) return;
    setState(() => _busy = true);
    try {
      final previous = _current?.chatBgImagePath ?? '';
      final saved = await _save(null);
      if (!saved) return;
      if (previous.isNotEmpty) {
        await _deleteIfUnused(previous);
      }
      if (mounted) {
        showLunaToast(context, '已恢复默认聊天背景');
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final platformBrightness = MediaQuery.platformBrightnessOf(context);
    return AnimatedBuilder(
      animation: _listenable,
      builder: (context, _) {
        final base = LunaRustBridge.appearanceConfig.value;
        final current = _current;
        final previewOverride = _draftColor != null
            ? RoleChatBackgroundDto(
                chatBgColor: _draftColor! | 0xFF000000,
                chatBgImagePath: '',
                chatWallpaperSeed: 0,
              )
            : current;
        final effectiveConfig = effectiveChatAppearance(base, previewOverride);
        final resolved = LunaThemeResolver.resolve(
          effectiveConfig,
          platformBrightness: platformBrightness,
          systemAccent: LunaMonetService.systemAccent.value,
          preferChatWallpaper: true,
        );
        final activeImagePath = effectiveConfig.chatBgImagePath;
        final hasRoleImage = current?.hasImage == true;
        final hasRoleColor = current?.hasColor == true;
        final hasCustom = current?.isCustom == true;

        return LunaSettingsPage(
          screenKey: RoleChatBackgroundScreen.screenKey,
          controller: _scroll,
          adaptiveGlass: true,
          header: LunaGlassPageHeader(
            title: '聊天背景',
            onBack: () => Navigator.maybePop(context),
          ),
          buildChildren: (context) {
            final foreground = LunaBackdropStyle.glassForegroundOf(context);
            final scheme = prism.Theme.of(context).colorScheme;
            final rowSurface = context.surfaceLevel.colorOf(scheme);
            final ringColor = LunaColors.accentOnFill(
              scheme.primary,
              rowSurface,
            );
            final selectedArgb = resolved.chatBackgroundColor.toARGB32();
            final customSelected =
                !hasRoleImage &&
                hasRoleColor &&
                (_draftColor != null ||
                    !_roleBgSwatches.any((s) => s.argb == selectedArgb));

            return [
              _RoleChatBgPreview(
                config: effectiveConfig,
                resolved: resolved,
                imagePath: activeImagePath,
              ),
              const SizedBox(height: 12),
              LunaSurface(
                borderRadius: prism.AppCorner.xl,
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(16, 13, 12, 13),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          LunaGlyph.photo(size: 19, color: foreground),
                          const SizedBox(width: 10),
                          Expanded(
                            child: Text(
                              '专属背景',
                              style: TextStyle(
                                color: foreground,
                                fontSize: 15,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                          ),
                          prism.PressSurface(
                            key: RoleChatBackgroundScreen.pickImageButtonKey,
                            fill: scheme.primaryContainer,
                            shape: prism.AppShape.full,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 13,
                              vertical: 7,
                            ),
                            inert: _busy,
                            onPressed: _busy ? null : _pickImage,
                            child: prism.FadeBox(
                              child: Text(
                                hasRoleImage ? '更换图片' : '相册图片',
                                key: ValueKey<bool>(hasRoleImage),
                                style: TextStyle(
                                  color: scheme.onPrimaryContainer,
                                  fontSize: 12.5,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                            ),
                          ),
                        ],
                      ),
                      const SizedBox(height: 10),
                      Wrap(
                        spacing: 9,
                        runSpacing: 6,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          for (final swatch in _roleBgSwatches)
                            _BgColorChoice(
                              key: ValueKey('role_bg_${swatch.argb}'),
                              label: '聊天背景 · ${swatch.label}',
                              foreground: foreground,
                              ringColor: ringColor,
                              selected:
                                  !hasRoleImage &&
                                  hasRoleColor &&
                                  _draftColor == null &&
                                  selectedArgb == swatch.argb,
                              fill: Color(swatch.argb),
                              onTap: () => _applySolidColor(swatch.argb),
                            ),
                          Builder(
                            builder: (anchor) => _BgColorChoice(
                              key: const ValueKey('role_bg_custom'),
                              label: '自定义聊天背景颜色',
                              foreground: foreground,
                              ringColor: ringColor,
                              selected: customSelected,
                              fill: customSelected ? Color(selectedArgb) : null,
                              icon: LunaGlyph.appearance(
                                size: 19,
                                color: customSelected
                                    ? LunaColors.onFill(Color(selectedArgb))
                                    : foreground,
                              ),
                              onTap: () => _openPalette(anchor, resolved),
                            ),
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
              ),
              if (hasCustom) ...[
                const SizedBox(height: 14),
                LunaSurface(
                  key: RoleChatBackgroundScreen.resetButtonKey,
                  borderRadius: prism.AppCorner.xl,
                  onTap: _busy ? null : _clearToDefault,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 18,
                    vertical: 14,
                  ),
                  child: Center(
                    child: Text(
                      '恢复默认背景',
                      style: TextStyle(
                        color: foreground,
                        fontSize: 15,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                ),
              ],
            ];
          },
        );
      },
    );
  }
}

class _RoleChatBgPreview extends StatelessWidget {
  const _RoleChatBgPreview({
    required this.config,
    required this.resolved,
    required this.imagePath,
  });

  final AppearanceConfigDto config;
  final LunaResolvedTheme resolved;
  final String imagePath;

  @override
  Widget build(BuildContext context) {
    final motion = context.motionDuration(prism.midDuration);
    final outerScheme = prism.Theme.of(context).colorScheme;
    final isLiquid = resolved.isLiquidGlass;
    return LunaSurface(
      borderRadius: 26,
      padding: const EdgeInsets.all(10),
      child: ClipPath(
        clipper: ShapeBorderClipper(shape: prism.AppShape.all(18)),
        child: LunaWallpaperAvailability.backdrop(
          path: imagePath,
          sampleOver: resolved.chatBackgroundColor,
          builder: (context, existingPath, light) {
            final chatColor = resolved.chatBackgroundColor;
            final brightness = existingPath != null
                ? resolved.brightness
                : (LunaColors.isLight(chatColor)
                      ? Brightness.light
                      : Brightness.dark);
            final effective = brightness == resolved.brightness
                ? resolved
                : LunaThemeResolver.resolve(
                    config,
                    platformBrightness: MediaQuery.platformBrightnessOf(
                      context,
                    ),
                    systemAccent: LunaMonetService.systemAccent.value,
                    preferChatWallpaper: true,
                    brightnessOverride: brightness,
                  );
            final chatScheme = effective.prismScheme;
            final inputFill = isLiquid
                ? ((light?.light ?? LunaColors.isLight(chatColor))
                      ? const Color(0x99FFFFFF)
                      : const Color(0x5218181D))
                : prism.SurfaceLevel.floatingOf(
                    chatScheme,
                  ).colorOf(chatScheme).withValues(
                    alpha: existingPath != null ? 0.88 : 1.0,
                  );
            final inputText = existingPath != null && isLiquid
                ? (light?.light == true
                          ? LunaColors.ivoryForeground
                          : LunaColors.pureWhite)
                      .withValues(alpha: 0.72)
                : chatScheme.onSurfaceVariant;
            return AnimatedContainer(
              duration: motion,
              curve: Curves.fastOutSlowIn,
              decoration: ShapeDecoration(
                color: chatColor,
                shape: prism.AppShape.all(18),
              ),
              foregroundDecoration: ShapeDecoration(
                shape: RoundedSuperellipseBorder(
                  borderRadius: BorderRadius.circular(18),
                  side: BorderSide(
                    color: outerScheme.outlineVariant.withValues(
                      alpha: existingPath != null ? 0.25 : 0.55,
                    ),
                    width: 0.6,
                  ),
                ),
              ),
              child: ConstrainedBox(
                constraints: const BoxConstraints(minHeight: 132),
                child: Stack(
                  fit: StackFit.passthrough,
                  children: [
                    Positioned.fill(
                      child: prism.FadeBox(
                        child: existingPath != null
                            ? Stack(
                                key: ValueKey<String>(existingPath),
                                fit: StackFit.expand,
                                children: [
                                  LunaCoverFileImage(path: existingPath),
                                  DecoratedBox(
                                    decoration: BoxDecoration(
                                      gradient: light!.scrim,
                                    ),
                                  ),
                                ],
                              )
                            : const SizedBox.shrink(
                                key: ValueKey<String>('no_role_bg'),
                              ),
                      ),
                    ),
                    Padding(
                      padding: const EdgeInsets.fromLTRB(12, 12, 12, 10),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Align(
                            alignment: Alignment.centerRight,
                            child: _bubble(
                              '晚风好温柔',
                              effective.userBubbleColor,
                              isUser: true,
                              duration: motion,
                            ),
                          ),
                          const SizedBox(height: 8),
                          Align(
                            alignment: Alignment.centerLeft,
                            child: _bubble(
                              '一起出去走走？',
                              effective.aiBubbleColor,
                              isUser: false,
                              duration: motion,
                            ),
                          ),
                          const SizedBox(height: 10),
                          Row(
                            children: [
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
                                  child: Text(
                                    '发一条消息…',
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      color: inputText,
                                      fontSize: 13,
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
                                  accent: effective.accentColor,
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
    );
  }

  Widget _bubble(
    String text,
    Color fill, {
    required bool isUser,
    required Duration duration,
  }) => AnimatedContainer(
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
    child: Builder(
      builder: (context) => AnimatedDefaultTextStyle(
        duration: duration,
        curve: Curves.fastOutSlowIn,
        style: DefaultTextStyle.of(context).style.copyWith(
          color: LunaColors.onFill(fill),
          fontSize: 13.5,
          fontWeight: FontWeight.w400,
        ),
        child: Text(text, maxLines: 1, overflow: TextOverflow.ellipsis),
      ),
    ),
  );
}

class _BgColorChoice extends StatelessWidget {
  const _BgColorChoice({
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
    final motion = context.motionDuration(prism.midDuration);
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
