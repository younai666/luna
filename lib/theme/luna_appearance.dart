import 'package:flutter/material.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/theme/luna_prism.dart' as prism;

/// Bitmask flags recording which color slots the user explicitly overrode
/// instead of following Monet / theme defaults.
abstract final class LunaCustomColorBit {
  static const int accent = 1 << 0;
  static const int chatBg = 1 << 1;
  static const int homeBg = 1 << 2;
  static const int userBubble = 1 << 3;
  static const int aiBubble = 1 << 4;
}

const lunaDefaultAppearance = AppearanceConfigDto(
  presetId: 'custom_colors',
  accentColor: 0xFFF973A8,
  chatBgColor: LunaColors.warmIvoryArgb,
  chatBgImagePath: '',
  settingsBgColor: LunaColors.warmIvoryArgb,
  settingsBgImagePath: '',
  userBubbleColor: LunaColors.defaultUserBubbleArgb,
  aiBubbleColor: LunaColors.defaultAiBubbleArgb,
  surfaceStyle: 'standard',
  themeMode: 'system',
  pureBlack: false,
  colorStyle: 'vivid',
  monetEnabled: true,
  homeWallpaperSeed: 0,
  chatWallpaperSeed: 0,
  customColorMask: 0,
  messageFontSize: 16,
);

extension LunaAppearanceConfigExt on AppearanceConfigDto {
  LunaSurfaceStyle get parsedSurfaceStyle => surfaceStyle == 'liquid_glass'
      ? LunaSurfaceStyle.liquidGlass
      : LunaSurfaceStyle.standard;

  ThemeMode get parsedThemeMode => switch (themeMode) {
    'light' => ThemeMode.light,
    'dark' => ThemeMode.dark,
    _ => ThemeMode.system,
  };

  prism.ColorStyle get parsedColorStyle => switch (colorStyle) {
    'tinted' => prism.ColorStyle.tinted,
    'soft' => prism.ColorStyle.soft,
    'monochrome' => prism.ColorStyle.monochrome,
    _ => prism.ColorStyle.vivid,
  };

  bool isCustomColor(int bit) => (customColorMask & bit) != 0;

  AppearanceConfigDto copyWith({
    String? presetId,
    int? accentColor,
    int? chatBgColor,
    String? chatBgImagePath,
    int? settingsBgColor,
    String? settingsBgImagePath,
    int? userBubbleColor,
    int? aiBubbleColor,
    String? surfaceStyle,
    String? themeMode,
    bool? pureBlack,
    String? colorStyle,
    bool? monetEnabled,
    int? homeWallpaperSeed,
    int? chatWallpaperSeed,
    int? customColorMask,
    int? messageFontSize,
  }) => AppearanceConfigDto(
    presetId: presetId ?? this.presetId,
    accentColor: accentColor ?? this.accentColor,
    chatBgColor: chatBgColor ?? this.chatBgColor,
    chatBgImagePath: chatBgImagePath ?? this.chatBgImagePath,
    settingsBgColor: settingsBgColor ?? this.settingsBgColor,
    settingsBgImagePath: settingsBgImagePath ?? this.settingsBgImagePath,
    userBubbleColor: userBubbleColor ?? this.userBubbleColor,
    aiBubbleColor: aiBubbleColor ?? this.aiBubbleColor,
    surfaceStyle: surfaceStyle ?? this.surfaceStyle,
    themeMode: themeMode ?? this.themeMode,
    pureBlack: pureBlack ?? this.pureBlack,
    colorStyle: colorStyle ?? this.colorStyle,
    monetEnabled: monetEnabled ?? this.monetEnabled,
    homeWallpaperSeed: homeWallpaperSeed ?? this.homeWallpaperSeed,
    chatWallpaperSeed: chatWallpaperSeed ?? this.chatWallpaperSeed,
    customColorMask: customColorMask ?? this.customColorMask,
    messageFontSize: messageFontSize ?? this.messageFontSize,
  );
}

String lunaSurfaceStyleKey(LunaSurfaceStyle style) => switch (style) {
  LunaSurfaceStyle.standard => 'standard',
  LunaSurfaceStyle.liquidGlass => 'liquid_glass',
};

String lunaThemeModeKey(ThemeMode mode) => switch (mode) {
  ThemeMode.system => 'system',
  ThemeMode.light => 'light',
  ThemeMode.dark => 'dark',
};

String lunaColorStyleKey(prism.ColorStyle style) => switch (style) {
  prism.ColorStyle.vivid => 'vivid',
  prism.ColorStyle.tinted => 'tinted',
  prism.ColorStyle.soft => 'soft',
  prism.ColorStyle.monochrome => 'monochrome',
};

String lunaColorStyleLabel(prism.ColorStyle style) => switch (style) {
  prism.ColorStyle.vivid => '鲜明',
  prism.ColorStyle.tinted => '轻染',
  prism.ColorStyle.soft => '柔和',
  prism.ColorStyle.monochrome => '单色',
};

extension LunaRoleChatBackgroundExt on RoleChatBackgroundDto {
  bool get hasImage => chatBgImagePath.isNotEmpty;
  bool get hasColor => !hasImage && chatBgColor != 0;
  bool get isCustom => hasImage || hasColor;
}

/// Applies a character card's optional chat background override onto [base]
/// without mutating global settings or other chats.
AppearanceConfigDto effectiveChatAppearance(
  AppearanceConfigDto base,
  RoleChatBackgroundDto? roleBg,
) {
  if (roleBg == null) return base;
  if (roleBg.hasImage) {
    return base.copyWith(
      chatBgImagePath: roleBg.chatBgImagePath,
      chatWallpaperSeed: roleBg.chatWallpaperSeed,
      customColorMask: base.customColorMask & ~LunaCustomColorBit.chatBg,
    );
  }
  if (roleBg.hasColor) {
    return base.copyWith(
      chatBgColor: roleBg.chatBgColor | 0xFF000000,
      chatBgImagePath: '',
      chatWallpaperSeed: 0,
      customColorMask: base.customColorMask | LunaCustomColorBit.chatBg,
    );
  }
  return base;
}
