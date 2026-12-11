import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Reads Android 12+ system Monet accent colors and extracts wallpaper seeds
/// off the build path using Flutter's built-in `ColorScheme.fromImageProvider`.
class LunaMonetService {
  const LunaMonetService._();

  static const MethodChannel _channel = MethodChannel('com.luna.luna/theme');

  static final ValueNotifier<Color?> systemAccent = ValueNotifier<Color?>(null);

  static bool get _isAndroid => !kIsWeb && Platform.isAndroid;

  /// Fetches `android.R.color.system_accent1_500` on Android 12+ (API 31+).
  static Future<Color?> refreshSystemAccent() async {
    if (!_isAndroid) return systemAccent.value;
    try {
      final int? argb = await _channel.invokeMethod<int>(
        'getSystemAccentColor',
      );
      final Color? next = argb == null ? null : Color(argb | 0xFF000000);
      if (systemAccent.value != next) {
        systemAccent.value = next;
      }
      return next;
    } on PlatformException {
      return systemAccent.value;
    } on MissingPluginException {
      return systemAccent.value;
    }
  }

  /// Asynchronously extracts a dominant Monet seed ARGB from a persisted
  /// wallpaper file without heavy third-party plugins.
  static Future<int> extractWallpaperSeed(String imagePath) async {
    final String trimmed = imagePath.trim();
    if (trimmed.isEmpty) return 0;
    final File file = File(trimmed);
    if (!await file.exists()) return 0;
    try {
      final ImageProvider provider = ResizeImage(
        FileImage(file),
        width: 96,
        height: 96,
      );
      final ColorScheme extracted = await ColorScheme.fromImageProvider(
        provider: provider,
        brightness: Brightness.light,
      );
      return extracted.primary.toARGB32() | 0xFF000000;
    } catch (_) {
      return 0;
    }
  }
}
