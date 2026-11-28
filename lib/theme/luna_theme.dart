import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Luna's pure-black visual palette and system chrome configuration.
class LunaColors {
  const LunaColors._();

  /// Pure OLED jet black background (zero gradients, zero color banding).
  static const Color pureBlack = Color(0xFF000000);

  /// Crisp clean white typography and minimalist rounded glyphs.
  static const Color primaryText = Color(0xFFF5F5F7);
  static const Color pureWhite = Color(0xFFFFFFFF);

  /// Signature Sakura Pink for the independent send button, cursor, and handle.
  static const Color sakuraPink = Color(0xFFF973A8);
  static const Color sakuraSelection = Color(0x45F973A8);

  /// Deep velvet wine-red capsule for user messages (right) on OLED black.
  static const Color userBubbleWine = Color(0xFF470125);
  static const Color wineRed = userBubbleWine;
  static const Color userBubbleBorder = Color(0x18FFFFFF);

  /// Warm candlelit cocoa-rosewood capsule for Luna AI replies (left) on OLED black.
  /// Strictly B < G < R (RGB 56, 29, 26) for zero purple/pink cast.
  static const Color aiBubbleCocoa = Color(0xFF381D1A);
  static const Color aiBubbleBorder = Color(0x1FFFD9C8);
}

void configureLunaSystemUi() {
  SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
  SystemChrome.setSystemUIOverlayStyle(
    const SystemUiOverlayStyle(
      statusBarColor: Colors.transparent,
      statusBarIconBrightness: Brightness.light,
      statusBarBrightness: Brightness.dark,
      systemNavigationBarColor: Colors.transparent,
      systemNavigationBarIconBrightness: Brightness.light,
      systemNavigationBarContrastEnforced: false,
    ),
  );
}

ThemeData buildLunaTheme({Color accentColor = LunaColors.sakuraPink}) {
  return ThemeData(
    brightness: Brightness.dark,
    useMaterial3: true,
    scaffoldBackgroundColor: LunaColors.pureBlack,
    canvasColor: LunaColors.pureBlack,
    colorScheme: ColorScheme.dark(
      surface: LunaColors.pureBlack,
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
