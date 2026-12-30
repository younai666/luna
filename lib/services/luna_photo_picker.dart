import 'dart:convert';
import 'dart:io';
import 'dart:isolate';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Prepared vision attachment. Detached jobs own their encoded files on disk.
@immutable
class LunaEncodedPhoto {
  const LunaEncodedPhoto({
    required this.mimeType,
    required this.base64Data,
    this.sliceCount = 0,
  }) : filePath = null,
       byteLength = null;

  const LunaEncodedPhoto.file({
    required this.mimeType,
    required String path,
    required this.byteLength,
    this.sliceCount = 0,
  }) : filePath = path,
       base64Data = '';

  final String mimeType;
  final String base64Data;
  final String? filePath;
  final int? byteLength;
  int get encodedLength => switch (byteLength) {
    final bytes? => 4 * ((bytes + 2) ~/ 3),
    null => base64Data.length,
  };
  final int sliceCount;
}

/// Reserve whole photos in the provided order before expanding eligible
/// tall-image slices. Leaving [maxVisionImagesInWindow] null keeps active
/// history blocks stable across turns so older images are neither evicted nor
/// downgraded mid-window when newer images arrive.
Future<Map<String, List<LunaEncodedPhoto>>> encodeVisionWindow(
  Iterable<MapEntry<String, LunaPickedPhoto>> photos, {
  required Future<LunaEncodedPhoto?> Function(LunaPickedPhoto) loadPhoto,
  required Future<List<LunaEncodedPhoto>> Function(LunaPickedPhoto, int)
  loadSlices,
  required bool Function() isCurrent,
  int? maxVisionImagesInWindow,
  int maxEncodedBytes = 16 * 1024 * 1024,
}) async {
  final selected = <(MapEntry<String, LunaPickedPhoto>, LunaEncodedPhoto)>[];
  var slots = maxVisionImagesInWindow;
  var bytes = maxEncodedBytes;
  for (final entry in photos) {
    if (slots == 0 || bytes == 0) break;
    final whole = await loadPhoto(entry.value);
    if (!isCurrent()) return {};
    if (whole == null || whole.encodedLength > bytes) continue;
    selected.add((entry, whole));
    if (slots != null) slots--;
    bytes -= whole.encodedLength;
  }

  // Keep earlier image blocks stable when newer photos arrive.
  final upgrades = <int, List<LunaEncodedPhoto>>{};
  for (var index = selected.length - 1; index >= 0; index--) {
    final (entry, whole) = selected[index];
    final fitsSlotBudget = slots == null || whole.sliceCount - 1 <= slots;
    if (whole.sliceCount >= 2 && fitsSlotBudget) {
      final slices = await loadSlices(entry.value, whole.sliceCount);
      if (!isCurrent()) return {};
      final extraBytes = slices.fold<int>(
        -whole.encodedLength,
        (total, slice) => total + slice.encodedLength,
      );
      if (slices.length == whole.sliceCount && extraBytes <= bytes) {
        upgrades[index] = slices;
        if (slots != null) slots -= slices.length - 1;
        bytes -= extraBytes;
      }
    }
  }

  final byMessage = <String, List<LunaEncodedPhoto>>{};
  for (final (index, (entry, whole)) in selected.indexed) {
    final images = byMessage.putIfAbsent(entry.key, () => []);
    final slices = upgrades[index];
    if (slices != null) {
      images.addAll(slices);
    } else {
      images.add(whole);
    }
  }
  return byMessage;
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

/// Bridges Flutter photo selection and capture to Android.
class LunaPhotoPicker {
  const LunaPhotoPicker._();

  static const MethodChannel _channel = MethodChannel('com.luna.luna/media');
  static final _controlCharacters = RegExp(r'[\x00-\x1F\x7F]');
  static bool _isPicking = false;

  static String errorMessage(Object error) {
    final code = error is PlatformException ? error.code : null;
    return switch (code) {
      'CAMERA_PERMISSION_DENIED' => '未允许使用相机',
      'GALLERY_PERMISSION_DENIED' => '未允许访问相册',
      'CAMERA_UNAVAILABLE' => '相机不可用',
      _ => '暂时无法添加这张图片',
    };
  }

  /// Opens the Android system Photo Picker and returns the picked photo, or
  /// `null` if the user cancels, a pick is already active, or the platform
  /// channel is unavailable (e.g. unit tests).
  static Future<LunaPickedPhoto?> pickPhoto({
    bool requireGalleryPermission = false,
  }) => _acquirePhoto(
    'pickPhoto',
    requireGalleryPermission: requireGalleryPermission,
  );

  static Future<LunaPickedPhoto?> capturePhoto() =>
      _acquirePhoto('capturePhoto');

  static Future<LunaPickedPhoto?> _acquirePhoto(
    String method, {
    bool requireGalleryPermission = false,
  }) async {
    if (_isPicking) return null;
    _isPicking = true;
    try {
      final Map<Object?, Object?>? raw = await _channel
          .invokeMapMethod<Object?, Object?>(method, {
            if (requireGalleryPermission) 'requireGalleryPermission': true,
          });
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
    } on PlatformException {
      if (requireGalleryPermission || method == 'capturePhoto') rethrow;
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
    LunaPickedPhoto photo, {
    String? detachedJobId,
    bool compactJpeg = false,
    bool preferFile = false,
  }) async {
    if (photo.path.isEmpty) return null;
    try {
      final Map<Object?, Object?>? raw = await _channel
          .invokeMapMethod<Object?, Object?>('encodePhotoForVision', {
            'path': photo.path,
            if (compactJpeg) 'compactJpeg': true,
            if (preferFile && !compactJpeg && detachedJobId == null)
              'preferFile': true,
            'jobId': ?detachedJobId,
          });
      if (raw != null) {
        return _readEncodedPhoto(raw);
      }
      return null;
    } on MissingPluginException {
      if (detachedJobId == null) return _encodeLocalPhoto(photo);
      return null;
    } on PlatformException {
      return null;
    }
  }

  static LunaEncodedPhoto? _readEncodedPhoto(Map<Object?, Object?> raw) {
    final mime = raw['mimeType'];
    final width = raw['sliceWidth'];
    final height = raw['sliceHeight'];
    if (mime is! String) return null;
    final count = width is int && height is int
        ? visionSliceCount(width, height)
        : 0;
    return switch (raw) {
      {'path': final String path, 'byteLength': final int length} =>
        LunaEncodedPhoto.file(
          mimeType: mime,
          path: path,
          byteLength: length,
          sliceCount: count,
        ),
      {'base64': final String data} when data.isNotEmpty => LunaEncodedPhoto(
        mimeType: mime,
        base64Data: data,
        sliceCount: count,
      ),
      _ => null,
    };
  }

  static Future<List<LunaEncodedPhoto>> encodePhotoSlicesForVision(
    LunaPickedPhoto photo,
    int count, {
    String? detachedJobId,
    bool preferFile = false,
  }) async {
    try {
      final raw = await _channel.invokeListMethod<Map<Object?, Object?>>(
        'encodePhotoSlicesForVision',
        {
          'path': photo.path,
          'count': count,
          if (preferFile && detachedJobId == null) 'preferFile': true,
          'jobId': ?detachedJobId,
        },
      );
      return [for (final value in raw ?? const <Map<Object?, Object?>>[]) ?_readEncodedPhoto(value)];
    } on PlatformException {
      return const [];
    } on MissingPluginException {
      return const [];
    }
  }

  static int visionSliceCount(int width, int height) {
    const maxLongEdge = 1536;
    const overlap = 24;
    final longEdge = math.max(width, height);
    final shortEdge = math.min(width, height);
    if (shortEdge <= 0 || longEdge < shortEdge * 3 || longEdge <= maxLongEdge) {
      return 0;
    }
    return math.min(4, 1 + (longEdge - overlap - 1) ~/ (maxLongEdge - overlap));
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

  /// Saves a generated image (preferring a direct Rust spool [filePath] for
  /// zero-Base64 handoff, with a [base64Data] fallback) or slices a 2x2 sprite
  /// sheet into a looping animated GIF89a on Android native.
  static Future<LunaPickedPhoto?> saveGeneratedMedia({
    String base64Data = '',
    String? filePath,
    required String mimeType,
    bool isSpriteSheetForGif = false,
  }) async {
    final hasFile = filePath != null && filePath.isNotEmpty;
    if (!hasFile && base64Data.trim().isEmpty) return null;
    try {
      final Map<Object?, Object?>? raw = await _channel
          .invokeMapMethod<Object?, Object?>(
            'saveGeneratedMedia',
            <String, Object?>{
              if (hasFile) 'filePath': filePath else 'base64': base64Data,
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
      if (hasFile) {
        final src = File(filePath);
        if (!src.existsSync()) return null;
        return LunaPickedPhoto(
          path: filePath,
          name: _sanitizeDisplayName(src.uri.pathSegments.lastOrNull),
        );
      }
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
    final String cleaned = rawName.replaceAll(_controlCharacters, '').trim();
    return cleaned.isEmpty ? 'photo.jpg' : cleaned;
  }
}
