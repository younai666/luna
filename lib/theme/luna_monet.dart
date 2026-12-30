import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

class LunaMonetService {
  const LunaMonetService._();

  static const MethodChannel _channel = MethodChannel('com.luna.luna/theme');

  static final ValueNotifier<Color?> systemAccent = ValueNotifier<Color?>(null);

  static bool get _isAndroid => !kIsWeb && Platform.isAndroid;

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
