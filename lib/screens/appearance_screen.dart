import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_secure_vault.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_color_palette.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_wallpaper_availability.dart';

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

enum _ColorField {
  accent('强调色', _accentSwatches),
  chatBackground('聊天背景', _backgroundSwatches),
  settingsBackground('设置背景', _backgroundSwatches),
  userBubble('我的气泡', _bubbleSwatches),
  aiBubble('AI 气泡', _bubbleSwatches);

  const _ColorField(this.title, this.swatches);

  final String title;
  final List<_Swatch> swatches;

  int colorOf(AppearanceConfigDto config) => switch (this) {
    accent => config.accentColor,
    chatBackground => config.chatBgColor,
    settingsBackground => config.settingsBgColor,
    userBubble => config.userBubbleColor,
    aiBubble => config.aiBubbleColor,
  };

  AppearanceConfigDto withColor(AppearanceConfigDto config, int color) =>
      _copyAppearance(
        config,
        accent: this == accent ? color : null,
        chat: this == chatBackground ? color : null,
        chatImage: this == chatBackground ? '' : null,
        settings: this == settingsBackground ? color : null,
        settingsImage: this == settingsBackground ? '' : null,
        user: this == userBubble ? color : null,
        ai: this == aiBubble ? color : null,
      );
}

AppearanceConfigDto _copyAppearance(
  AppearanceConfigDto config, {
  int? accent,
  int? chat,
  String? chatImage,
  int? settings,
  String? settingsImage,
  int? user,
  int? ai,
}) => AppearanceConfigDto(
  presetId: lunaDefaultAppearance.presetId,
  accentColor: accent ?? config.accentColor,
  chatBgColor: chat ?? config.chatBgColor,
  chatBgImagePath: chatImage ?? config.chatBgImagePath,
  settingsBgColor: settings ?? config.settingsBgColor,
  settingsBgImagePath: settingsImage ?? config.settingsBgImagePath,
  userBubbleColor: user ?? config.userBubbleColor,
  aiBubbleColor: ai ?? config.aiBubbleColor,
);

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
  final _scrollController = ScrollController();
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
      if (mounted) showLunaToast(context, '无法保存外观', isError: true);
      return false;
    }
  }

  Future<void> _openPalette(BuildContext anchor, _ColorField field) async {
    final initialColor = Color(field.colorOf(_saved) | 0xFF000000);
    final backdrop = LunaBackdropStyle.solidColorOf(anchor);
    HapticFeedback.selectionClick();
    setState(() => _draft = (field: field, color: initialColor));
    final color = await showLunaColorPalette(
      anchor,
      initialColor: initialColor,
      backdrop: backdrop,
      editsBackdrop: field == _ColorField.settingsBackground,
      onPreview: (color) {
        if (mounted) setState(() => _draft = (field: field, color: color));
      },
    );
    if (!mounted) return;
    setState(() => _draft = null);
    if (color != null) await _save(field.withColor(_saved, color.toARGB32()));
  }

  Future<void> _pickBackgroundImage({required bool isChat}) async {
    HapticFeedback.selectionClick();
    final slot = isChat ? 'chat' : 'settings';
    try {
      final picked = await LunaPhotoPicker.pickPhoto();
      if (picked == null || !mounted) return;
      final path = await LunaSecureVault.persistBackgroundImage(
        sourcePath: picked.path,
        slot: slot,
      );
      if (!mounted) {
        await LunaSecureVault.clearBackgroundImage(slot, onlyPath: path);
        return;
      }
      final current = _saved;
      final previous = isChat
          ? current.chatBgImagePath
          : current.settingsBgImagePath;
      final saved = await _save(
        _copyAppearance(
          current,
          chatImage: isChat ? path : null,
          settingsImage: isChat ? null : path,
        ),
      );
      final unused = saved ? previous : path;
      if (unused.isNotEmpty && (!saved || unused != path)) {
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
    final current = _saved;
    final path = isChat ? current.chatBgImagePath : current.settingsBgImagePath;
    if (path.isEmpty) return;
    final saved = await _save(
      _copyAppearance(
        current,
        chatImage: isChat ? '' : null,
        settingsImage: isChat ? null : '',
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
    final current = _saved;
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
      if (mounted) showLunaToast(context, '已恢复默认外观');
    } on PlatformException {
      if (mounted) showLunaToast(context, '无法移除背景图片', isError: true);
    }
  }

  @override
  Widget build(BuildContext context) {
    final safe = MediaQuery.paddingOf(context);
    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (context, saved, _) {
        final draft = _draft;
        final config = draft == null
            ? saved
            : draft.field.withColor(saved, draft.color.toARGB32());
        return Scaffold(
          key: AppearanceScreen.screenKey,
          backgroundColor: LunaColors.defaultBackground,
          body: LunaPageBackdrop(
            isChat: false,
            adaptiveGlass: true,
            preview: config,
            child: Stack(
              children: [
                Positioned.fill(
                  top: safe.top + 76,
                  child: Column(
                    children: [
                      Padding(
                        padding: const EdgeInsets.fromLTRB(16, 0, 16, 12),
                        child: _AppearancePreview(
                          config: config,
                          settings:
                              draft?.field == _ColorField.settingsBackground,
                        ),
                      ),
                      Expanded(
                        child: LiquidGlassTransformScope(
                          repaint: _scrollController,
                          child: ListView(
                            controller: _scrollController,
                            padding: EdgeInsets.fromLTRB(
                              16,
                              0,
                              16,
                              safe.bottom + 24,
                            ),
                            children: [
                              LiquidGlassCard(
                                rimAngleRad: -0.42,
                                child: _buildColorRow(
                                  _ColorField.accent,
                                  config,
                                ),
                              ),
                              const SizedBox(height: 12),
                              LiquidGlassCard(
                                rimAngleRad: 0.64,
                                child: Column(
                                  children: [
                                    _buildColorRow(
                                      _ColorField.chatBackground,
                                      config,
                                    ),
                                    const LunaGlassCardDivider(),
                                    _buildColorRow(
                                      _ColorField.settingsBackground,
                                      config,
                                    ),
                                  ],
                                ),
                              ),
                              const SizedBox(height: 12),
                              LiquidGlassCard(
                                rimAngleRad: -0.96,
                                child: Column(
                                  children: [
                                    _buildColorRow(
                                      _ColorField.userBubble,
                                      config,
                                    ),
                                    const LunaGlassCardDivider(),
                                    _buildColorRow(
                                      _ColorField.aiBubble,
                                      config,
                                    ),
                                  ],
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
                    title: '外观',
                    backButtonKey: AppearanceScreen.backButtonKey,
                    backRimAngleRad: -0.32,
                    onBack: () => Navigator.of(context).maybePop(),
                    trailing: LiquidGlassCircleButton(
                      key: AppearanceScreen.resetButtonKey,
                      rimIntensity: 0.66,
                      rimAngleRad: 0.54,
                      semanticsLabel: '恢复默认外观',
                      onTap: _resetDefaults,
                      child: Builder(
                        builder: (context) => LunaGlyph.refresh(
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

  Widget _buildColorRow(_ColorField field, AppearanceConfigDto config) {
    final path = switch (field) {
      _ColorField.chatBackground => config.chatBgImagePath,
      _ColorField.settingsBackground => config.settingsBgImagePath,
      _ => null,
    };
    final isChat = field == _ColorField.chatBackground;
    Widget row(bool hasImage) => _AppearanceColorRow(
      field: field,
      selectedColor: field.colorOf(config),
      hasImage: hasImage,
      previewing: _draft?.field == field,
      imageButtonKey: path == null
          ? null
          : isChat
          ? AppearanceScreen.chatBgImageButtonKey
          : AppearanceScreen.settingsBgImageButtonKey,
      onPickImage: path == null
          ? null
          : () => _pickBackgroundImage(isChat: isChat),
      onClearImage: path == null
          ? null
          : () => _clearBackgroundImage(isChat: isChat),
      onSwatch: (color) => _save(field.withColor(_saved, color)),
      onPalette: field == _ColorField.accent
          ? null
          : (anchor) => _openPalette(anchor, field),
    );
    return path == null
        ? row(false)
        : LunaWallpaperAvailability(
            path: path,
            builder: (_, existingPath) => row(existingPath != null),
          );
  }
}

class _AppearancePreview extends StatelessWidget {
  const _AppearancePreview({required this.config, required this.settings});

  final AppearanceConfigDto config;
  final bool settings;

  @override
  Widget build(BuildContext context) {
    return LiquidGlassCard(
      borderRadius: 26,
      rimAngleRad: 0.26,
      padding: const EdgeInsets.all(9),
      child: settings
          ? SizedBox(
              key: const Key('luna_appearance_settings_preview'),
              height: 111,
              child: Center(
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    LunaGlyph.appearance(
                      color: LunaBackdropStyle.glassForegroundOf(context),
                      size: 20,
                    ),
                    const SizedBox(width: 8),
                    Text(
                      '设置背景',
                      style: TextStyle(
                        fontSize: 15,
                        fontWeight: FontWeight.w600,
                        color: LunaBackdropStyle.glassForegroundOf(context),
                      ),
                    ),
                  ],
                ),
              ),
            )
          : ClipRRect(
              borderRadius: BorderRadius.circular(18),
              child: LunaWallpaperAvailability(
                path: config.chatBgImagePath,
                builder: (_, existingPath) {
                  final chatColor = Color(config.chatBgColor);
                  return ColoredBox(
                    key: const Key('luna_appearance_chat_preview'),
                    color: chatColor,
                    child: ConstrainedBox(
                      constraints: const BoxConstraints(minHeight: 111),
                      child: Stack(
                        fit: StackFit.passthrough,
                        children: [
                          if (existingPath != null)
                            Positioned.fill(
                              child: Stack(
                                fit: StackFit.expand,
                                children: [
                                  LunaCoverFileImage(path: existingPath),
                                  const ColoredBox(color: Color(0x88000000)),
                                ],
                              ),
                            ),
                          Padding(
                            padding: const EdgeInsets.fromLTRB(13, 12, 12, 11),
                            child: Column(
                              mainAxisSize: MainAxisSize.min,
                              mainAxisAlignment: MainAxisAlignment.spaceBetween,
                              children: [
                                Align(
                                  alignment: Alignment.centerRight,
                                  child: _bubble(
                                    '晚风好温柔',
                                    Color(config.userBubbleColor),
                                    isUser: true,
                                  ),
                                ),
                                Row(
                                  mainAxisAlignment:
                                      MainAxisAlignment.spaceBetween,
                                  children: [
                                    Flexible(
                                      child: _bubble(
                                        '一起出去走走？',
                                        Color(config.aiBubbleColor),
                                        isUser: false,
                                      ),
                                    ),
                                    const SizedBox(width: 8),
                                    LunaBackdropStyle(
                                      solidColor: existingPath == null
                                          ? chatColor
                                          : null,
                                      child: LunaSendButtonFace(
                                        accent: Color(config.accentColor),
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

  Widget _bubble(String text, Color fill, {required bool isUser}) => Container(
    key: Key(
      isUser ? 'luna_appearance_user_preview' : 'luna_appearance_ai_preview',
    ),
    padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 7),
    decoration: BoxDecoration(
      color: fill,
      borderRadius: BorderRadius.circular(16),
      border: Border.all(
        color: LunaColors.bubbleBorder(fill, isUser: isUser),
        width: 0.6,
      ),
    ),
    child: Text(
      text,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      style: TextStyle(color: LunaColors.onFill(fill), fontSize: 13.5),
    ),
  );
}

class _AppearanceColorRow extends StatelessWidget {
  const _AppearanceColorRow({
    required this.field,
    required this.selectedColor,
    required this.hasImage,
    required this.previewing,
    required this.onSwatch,
    this.imageButtonKey,
    this.onPickImage,
    this.onClearImage,
    this.onPalette,
  });

  final _ColorField field;
  final int selectedColor;
  final bool hasImage;
  final bool previewing;
  final Key? imageButtonKey;
  final VoidCallback? onPickImage;
  final VoidCallback? onClearImage;
  final ValueChanged<int> onSwatch;
  final ValueChanged<BuildContext>? onPalette;

  @override
  Widget build(BuildContext context) {
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    final customSelected =
        !hasImage &&
        (previewing ||
            !field.swatches.any((swatch) => swatch.argb == selectedColor));
    final isBackground = imageButtonKey != null;
    final glyph = switch (field) {
      _ColorField.accent => LunaGlyph.sparkleStar(size: 18, color: foreground),
      _ColorField.chatBackground || _ColorField.settingsBackground =>
        LunaGlyph.photo(size: 18, color: foreground),
      _ => LunaGlyph.bubble(size: 18, color: foreground),
    };
    return Padding(
      padding: const EdgeInsets.fromLTRB(17, 11, 12, 12),
      child: Material(
        type: MaterialType.transparency,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                glyph,
                const SizedBox(width: 9),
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
                if (isBackground) ...[
                  if (hasImage)
                    IconButton(
                      tooltip: '移除${field.title}图片',
                      constraints: const BoxConstraints(
                        minWidth: 38,
                        minHeight: 38,
                      ),
                      color: foreground,
                      onPressed: onClearImage,
                      icon: LunaGlyph.trash(size: 16, color: foreground),
                    ),
                  TextButton(
                    key: imageButtonKey,
                    style: TextButton.styleFrom(
                      foregroundColor: foreground,
                      visualDensity: VisualDensity.compact,
                    ),
                    onPressed: onPickImage,
                    child: Text(hasImage ? '更换图片' : '相册图片'),
                  ),
                ],
              ],
            ),
            if (!isBackground) const SizedBox(height: 6),
            Wrap(
              spacing: isBackground ? 9 : 6,
              runSpacing: 4,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                for (final swatch in field.swatches)
                  _ColorChoice(
                    key: ValueKey('${field.name}_${swatch.argb}'),
                    label: '${field.title} · ${swatch.label}',
                    foreground: foreground,
                    selected:
                        !hasImage &&
                        !previewing &&
                        selectedColor == swatch.argb,
                    fill: Color(swatch.argb),
                    onTap: () => onSwatch(swatch.argb),
                  ),
                if (onPalette != null)
                  Builder(
                    builder: (anchor) => _ColorChoice(
                      key: ValueKey('${field.name}_custom'),
                      label: '自定义${field.title}颜色',
                      foreground: foreground,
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
    required this.selected,
    required this.onTap,
    this.fill,
    this.icon,
  });

  final String label;
  final Color foreground;
  final bool selected;
  final VoidCallback onTap;
  final Color? fill;
  final Widget? icon;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      label: label,
      button: true,
      selected: selected,
      child: InkWell(
        customBorder: const CircleBorder(),
        onTap: onTap,
        child: SizedBox.square(
          dimension: 37,
          child: Padding(
            padding: const EdgeInsets.all(2),
            child: DecoratedBox(
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                border: Border.all(
                  color: foreground.withAlpha(selected ? 0xDE : 0x36),
                  width: selected ? 1.8 : 0.7,
                ),
              ),
              child: Padding(
                padding: const EdgeInsets.all(3),
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    shape: BoxShape.circle,
                    color: fill,
                  ),
                  child: Center(child: icon),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
