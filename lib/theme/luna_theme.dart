import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Luna's base palette and contrast helpers.
class LunaColors {
  const LunaColors._();

  /// Pure OLED jet black background (zero gradients, zero color banding).
  static const Color pureBlack = Color(0xFF000000);
  static const int defaultBackgroundArgb = 0xFF0D0C0B;
  static const Color defaultBackground = Color(defaultBackgroundArgb);
  static const int warmIvoryArgb = 0xFFF4EBDD;
  static const Color ivoryForeground = Color(0xFF302820);

  /// Crisp clean white typography and minimalist rounded glyphs.
  static const Color primaryText = Color(0xFFF5F5F7);
  static const Color pureWhite = Color(0xFFFFFFFF);

  /// Signature Sakura Pink for the independent send button, cursor, and handle.
  static const Color sakuraPink = Color(0xFFF973A8);
  static const Color sakuraSelection = Color(0x45F973A8);

  static const int defaultUserBubbleArgb = 0xFF57388B;
  static const int defaultAiBubbleArgb = 0xFF2C2C30;
  static const Color userBubbleBorder = Color(0x18FFFFFF);
  static const Color aiBubbleBorder = Color(0x26E2EBFF);

  // The WCAG contrast ratios for black and white cross at this luminance.
  static bool isLight(Color fill) => fill.computeLuminance() >= 0.17913;

  static Color onFill(Color fill) => isLight(fill) ? pureBlack : pureWhite;

  static Color accentOnGlass(BuildContext context, Color accent) {
    final surface =
        LunaBackdropStyle.solidColorOf(context) ??
        Theme.of(context).colorScheme.surface;
    return accentOnFill(accent, surface);
  }

  static Color accentOnFill(Color accent, Color surface) {
    final luminance = surface.computeLuminance() + .05;
    bool readable(Color color) {
      final ink = color.computeLuminance() + .05;
      return (ink > luminance ? ink / luminance : luminance / ink) >= 4.5;
    }

    if (readable(accent)) return accent;
    final ink = onFill(surface);
    var low = 0.0;
    var high = 1.0;
    for (var i = 0; i < 8; i++) {
      final blend = (low + high) / 2;
      if (readable(Color.lerp(accent, ink, blend)!)) {
        high = blend;
      } else {
        low = blend;
      }
    }
    return Color.lerp(accent, ink, high)!;
  }

  static Color warningOnGlass(BuildContext context) =>
      accentOnGlass(context, Theme.of(context).colorScheme.error);

  static Color bubbleBorder(Color fill, {required bool isUser}) => isLight(fill)
      ? const Color(0x28000000)
      : isUser
      ? userBubbleBorder
      : aiBubbleBorder;
}

enum LunaGlassTone {
  ambient(0.0),
  light(1.0),
  darkOverLight(-1.0);

  const LunaGlassTone(this.shaderValue);

  final double shaderValue;
}

class LunaBackdropStyle extends InheritedWidget {
  const LunaBackdropStyle({
    super.key,
    required this.solidColor,
    this.adaptiveGlass = true,
    required super.child,
  });

  final Color? solidColor;

  /// Opted-in surfaces use adaptive foregrounds. Existing fixed-light content
  /// needs a dark glass tint when displayed over a light canvas.
  final bool adaptiveGlass;

  static Color? solidColorOf(BuildContext context) => context
      .dependOnInheritedWidgetOfExactType<LunaBackdropStyle>()
      ?.solidColor;

  static LunaGlassTone glassToneOf(BuildContext context) {
    final style = context
        .dependOnInheritedWidgetOfExactType<LunaBackdropStyle>();
    final color = style?.solidColor;
    if (color == null || !LunaColors.isLight(color)) {
      return LunaGlassTone.ambient;
    }
    return style!.adaptiveGlass
        ? LunaGlassTone.light
        : LunaGlassTone.darkOverLight;
  }

  static Color glassForegroundOf(BuildContext context) =>
      glassToneOf(context) == LunaGlassTone.light
      ? LunaColors.ivoryForeground
      : LunaColors.pureWhite;

  static Color pageForegroundOf(BuildContext context) {
    final color = solidColorOf(context);
    if (color == null) return LunaColors.primaryText;
    if (color.computeLuminance() >= 0.30) return LunaColors.ivoryForeground;
    return LunaColors.onFill(color);
  }

  @override
  bool updateShouldNotify(LunaBackdropStyle oldWidget) =>
      solidColor != oldWidget.solidColor ||
      adaptiveGlass != oldWidget.adaptiveGlass;
}

const lunaDarkUiOverlayStyle = SystemUiOverlayStyle(
  statusBarColor: Colors.transparent,
  statusBarIconBrightness: Brightness.light,
  statusBarBrightness: Brightness.dark,
  systemNavigationBarColor: Colors.transparent,
  systemNavigationBarIconBrightness: Brightness.light,
  systemNavigationBarContrastEnforced: false,
);

final lunaLightUiOverlayStyle = lunaDarkUiOverlayStyle.copyWith(
  statusBarIconBrightness: Brightness.dark,
  statusBarBrightness: Brightness.light,
  systemNavigationBarIconBrightness: Brightness.dark,
);

void configureLunaSystemUi() {
  SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
  SystemChrome.setSystemUIOverlayStyle(lunaDarkUiOverlayStyle);
}

ThemeData buildLunaTheme({Color accentColor = LunaColors.sakuraPink}) {
  return ThemeData(
    brightness: Brightness.dark,
    useMaterial3: true,
    scaffoldBackgroundColor: LunaColors.defaultBackground,
    canvasColor: LunaColors.defaultBackground,
    colorScheme: ColorScheme.dark(
      surface: LunaColors.defaultBackground,
      onSurface: LunaColors.primaryText,
      primary: accentColor,
    ),
    textSelectionTheme: TextSelectionThemeData(
      cursorColor: accentColor,
      selectionColor: accentColor.withAlpha(0x45),
      selectionHandleColor: accentColor,
    ),
  );
}
