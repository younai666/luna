import 'dart:convert';
import 'dart:io';
import 'dart:isolate';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Base64-encoded image ready for multimodal LLM APIs.
@immutable
class LunaEncodedPhoto {
  const LunaEncodedPhoto({required this.mimeType, required this.base64Data});

  final String mimeType;
  final String base64Data;
}

/// Metadata for a user-picked photo returned from the native Android Photo Picker.
@immutable
class LunaPickedPhoto {
  const LunaPickedPhoto({required this.path, required this.name});

  final String path;
  final String name;

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is LunaPickedPhoto &&
          runtimeType == other.runtimeType &&
          path == other.path &&
          name == other.name;

  @override
  int get hashCode => Object.hash(path, name);
}

/// Bridges Flutter photo selection to Android's zero-permission native Photo Picker.
class LunaPhotoPicker {
  const LunaPhotoPicker._();

  static const MethodChannel _channel = MethodChannel('com.luna.luna/media');
  static final _controlCharacters = RegExp(r'[\x00-\x1F\x7F]');
  static bool _isPicking = false;

  /// Opens the Android system Photo Picker and returns the picked photo, or
  /// `null` if the user cancels, a pick is already active, or the platform
  /// channel is unavailable (e.g. unit tests).
  static Future<LunaPickedPhoto?> pickPhoto() async {
    if (_isPicking) return null;
    _isPicking = true;
    try {
      final Map<Object?, Object?>? raw = await _channel
          .invokeMapMethod<Object?, Object?>('pickPhoto');
      if (raw == null) return null;

      final Object? rawPath = raw['path'];
      if (rawPath is! String || rawPath.isEmpty) return null;

      final Object? rawName = raw['name'];
      final String sanitizedName = _sanitizeDisplayName(
        rawName is String ? rawName : null,
      );

      return LunaPickedPhoto(path: rawPath, name: sanitizedName);
    } on MissingPluginException {
      return null;
    } catch (_) {
      return null;
    } finally {
      _isPicking = false;
    }
  }

  static Future<void> saveOriginalToGallery(String path) =>
      _channel.invokeMethod<void>('saveOriginalToGallery', {'path': path});

  /// Encodes a local photo as a vision-ready base64 payload (resized/transcoded
  /// on a background thread via Android native `BitmapFactory`, with a pure-Dart
  /// file fallback for tests/non-Android runtimes).
  static Future<LunaEncodedPhoto?> encodePhotoForVision(
    LunaPickedPhoto photo,
  ) async {
    if (photo.path.isEmpty) return null;
    try {
      final Map<Object?, Object?>? raw = await _channel
          .invokeMapMethod<Object?, Object?>(
            'encodePhotoForVision',
            <String, Object?>{'path': photo.path},
          );
      if (raw != null) {
        final Object? mime = raw['mimeType'];
        final Object? b64 = raw['base64'];
        if (mime is String && b64 is String && b64.isNotEmpty) {
          return LunaEncodedPhoto(mimeType: mime, base64Data: b64);
        }
      }
      return null;
    } on MissingPluginException {
      return _encodeLocalPhoto(photo);
    } catch (_) {
      return null;
    }
  }

  static Future<LunaEncodedPhoto?> _encodeLocalPhoto(LunaPickedPhoto photo) =>
      Isolate.run(() {
        const int maxBytes = 10 * 1024 * 1024;
        try {
          final File file = File(photo.path);
          if (file.lengthSync() > maxBytes) return null;
          final List<int> bytes = file.readAsBytesSync();
          if (bytes.isEmpty || bytes.length > maxBytes) return null;
          return LunaEncodedPhoto(
            mimeType: _sniffImageMime(bytes, photo.name),
            base64Data: base64Encode(bytes),
          );
        } on FileSystemException {
          return null;
        }
      }, debugName: 'Luna local photo encoder');

  static String _sniffImageMime(List<int> bytes, String name) {
    if (bytes.length >= 8 &&
        bytes[0] == 0x89 &&
        bytes[1] == 0x50 &&
        bytes[2] == 0x4E &&
        bytes[3] == 0x47) {
      return 'image/png';
    }
    if (bytes.length >= 3 &&
        bytes[0] == 0xFF &&
        bytes[1] == 0xD8 &&
        bytes[2] == 0xFF) {
      return 'image/jpeg';
    }
    if (bytes.length >= 6 &&
        bytes[0] == 0x47 &&
        bytes[1] == 0x49 &&
        bytes[2] == 0x46) {
      return 'image/gif';
    }
    if (bytes.length >= 12 &&
        bytes[0] == 0x52 &&
        bytes[1] == 0x49 &&
        bytes[2] == 0x46 &&
        bytes[3] == 0x46 &&
        bytes[8] == 0x57 &&
        bytes[9] == 0x45 &&
        bytes[10] == 0x42 &&
        bytes[11] == 0x50) {
      return 'image/webp';
    }
    final String lower = name.toLowerCase();
    if (lower.endsWith('.png')) return 'image/png';
    if (lower.endsWith('.webp')) return 'image/webp';
    if (lower.endsWith('.gif')) return 'image/gif';
    return 'image/jpeg';
  }

  /// Saves a base64-encoded generated image (or slices a 2x2 sprite sheet into
  /// a looping animated GIF89a on Android native) into app cache and returns a
  /// ready-to-render [LunaPickedPhoto].
  static Future<LunaPickedPhoto?> saveGeneratedMedia({
    required String base64Data,
    required String mimeType,
    bool isSpriteSheetForGif = false,
  }) async {
    if (base64Data.trim().isEmpty) return null;
    try {
      final Map<Object?, Object?>? raw = await _channel
          .invokeMapMethod<Object?, Object?>(
            'saveGeneratedMedia',
            <String, Object?>{
              'base64': base64Data,
              'mimeType': mimeType,
              'isSpriteSheetForGif': isSpriteSheetForGif,
            },
          );
      if (raw != null) {
        final Object? path = raw['path'];
        final Object? name = raw['name'];
        if (path is String && path.isNotEmpty) {
          return LunaPickedPhoto(
            path: path,
            name: _sanitizeDisplayName(name is String ? name : null),
          );
        }
      }
      return null;
    } on MissingPluginException {
      if (isSpriteSheetForGif) return null;
      return _saveLocalMedia(base64Data, mimeType);
    } catch (_) {
      return null;
    }
  }

  static Future<LunaPickedPhoto?> _saveLocalMedia(
    String base64Data,
    String mimeType,
  ) => Isolate.run(() {
    const int maxBytes = 48 * 1024 * 1024;
    if (base64Data.length > 4 * ((maxBytes + 2) ~/ 3)) return null;
    try {
      final List<int> bytes = base64Decode(base64Data);
      if (bytes.isEmpty || bytes.length > maxBytes) return null;
      final String ext = switch (mimeType.toLowerCase()) {
        'image/gif' => 'gif',
        'image/png' => 'png',
        'image/webp' => 'webp',
        _ => 'jpg',
      };
      final String name =
          'luna_gen_${DateTime.now().microsecondsSinceEpoch}.$ext';
      final File out = File('${Directory.systemTemp.path}/$name');
      out.writeAsBytesSync(bytes, flush: true);
      return LunaPickedPhoto(path: out.path, name: name);
    } on Exception {
      return null;
    }
  }, debugName: 'Luna local media writer');

  static String _sanitizeDisplayName(String? rawName) {
    if (rawName == null) return 'photo.jpg';
    final String cleaned = rawName
        .replaceAll(_controlCharacters, '')
        .trim();
    return cleaned.isEmpty ? 'photo.jpg' : cleaned;
  }
}
