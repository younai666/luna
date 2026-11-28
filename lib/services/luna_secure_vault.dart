import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Cache cleanup statistics returned by Android native storage maintenance.
@immutable
class LunaCacheClearResult {
  const LunaCacheClearResult({
    required this.deletedCount,
    required this.freedBytes,
  });

  final int deletedCount;
  final int freedBytes;
}

/// Hardware-backed Android Keystore (AES-256-GCM) secret vault channel for API keys
/// and app-private storage helpers. Never stores API keys in plain SharedPreferences
/// or JSON files.
class LunaSecureVault {
  const LunaSecureVault._();

  static const MethodChannel _channel = MethodChannel('com.luna.luna/vault');

  static Future<String?> getStorageDir() async {
    try {
      final String? path = await _channel.invokeMethod<String>('getStorageDir');
      return (path != null && path.trim().isNotEmpty) ? path : null;
    } on MissingPluginException {
      return null;
    } catch (error) {
      if (kDebugMode) {
        debugPrint('[LunaSecureVault] getStorageDir skipped: $error');
      }
      return null;
    }
  }

  static Future<bool> saveApiKey(String secret) async {
    try {
      final bool? ok = await _channel.invokeMethod<bool>(
        'saveApiKey',
        <String, String>{'secret': secret},
      );
      return ok ?? false;
    } on MissingPluginException {
      // Headless widget tests without native Android host.
      return true;
    } catch (error) {
      if (kDebugMode) {
        debugPrint('[LunaSecureVault] saveApiKey failed: $error');
      }
      rethrow;
    }
  }

  static Future<String> loadApiKey() async {
    try {
      final String? value = await _channel.invokeMethod<String>('loadApiKey');
      return value ?? '';
    } on MissingPluginException {
      return '';
    } catch (error) {
      if (kDebugMode) {
        debugPrint('[LunaSecureVault] loadApiKey failed: $error');
      }
      return '';
    }
  }

  static Future<bool> deleteApiKey() async {
    try {
      final bool? ok = await _channel.invokeMethod<bool>('deleteApiKey');
      return ok ?? false;
    } on MissingPluginException {
      return true;
    } catch (error) {
      if (kDebugMode) {
        debugPrint('[LunaSecureVault] deleteApiKey failed: $error');
      }
      rethrow;
    }
  }

  static Future<bool> saveImageApiKey(String secret) async {
    try {
      final bool? ok = await _channel.invokeMethod<bool>(
        'saveApiKey',
        <String, String>{'secret': secret, 'slot': 'image'},
      );
      return ok ?? false;
    } on MissingPluginException {
      return true;
    } catch (error) {
      if (kDebugMode) {
        debugPrint('[LunaSecureVault] saveImageApiKey failed: $error');
      }
      rethrow;
    }
  }

  static Future<String> loadImageApiKey() async {
    try {
      final String? value = await _channel.invokeMethod<String>(
        'loadApiKey',
        <String, String>{'slot': 'image'},
      );
      return value ?? '';
    } on MissingPluginException {
      return '';
    } catch (error) {
      if (kDebugMode) {
        debugPrint('[LunaSecureVault] loadImageApiKey failed: $error');
      }
      return '';
    }
  }

  static Future<bool> deleteImageApiKey() async {
    try {
      final bool? ok = await _channel.invokeMethod<bool>(
        'deleteApiKey',
        <String, String>{'slot': 'image'},
      );
      return ok ?? false;
    } on MissingPluginException {
      return true;
    } catch (error) {
      if (kDebugMode) {
        debugPrint('[LunaSecureVault] deleteImageApiKey failed: $error');
      }
      rethrow;
    }
  }

  static Future<bool> hasApiKey() async {
    try {
      final bool? exists = await _channel.invokeMethod<bool>('hasApiKey');
      return exists ?? false;
    } on MissingPluginException {
      return false;
    } catch (_) {
      return false;
    }
  }

  static Future<LunaCacheClearResult> clearPhotoCache() async {
    try {
      final Map<Object?, Object?>? raw = await _channel
          .invokeMethod<Map<Object?, Object?>>('clearPhotoCache');
      if (raw == null) {
        return const LunaCacheClearResult(deletedCount: 0, freedBytes: 0);
      }
      final int deleted = (raw['deletedCount'] as num?)?.toInt() ?? 0;
      final int bytes = (raw['freedBytes'] as num?)?.toInt() ?? 0;
      return LunaCacheClearResult(deletedCount: deleted, freedBytes: bytes);
    } on MissingPluginException {
      return const LunaCacheClearResult(deletedCount: 0, freedBytes: 0);
    } catch (error) {
      if (kDebugMode) {
        debugPrint('[LunaSecureVault] clearPhotoCache failed: $error');
      }
      return const LunaCacheClearResult(deletedCount: 0, freedBytes: 0);
    }
  }

  /// Copies a picked image into app-private permanent storage (`chat` or `settings`)
  /// so silent cache pruning never deletes user-selected custom wallpapers.
  static Future<String> persistBackgroundImage({
    required String sourcePath,
    required String slot,
  }) async {
    try {
      final String? saved = await _channel.invokeMethod<String>(
        'persistBackgroundImage',
        <String, String>{'sourcePath': sourcePath, 'slot': slot},
      );
      return saved ?? sourcePath;
    } on MissingPluginException {
      return sourcePath;
    } catch (error) {
      if (kDebugMode) {
        debugPrint('[LunaSecureVault] persistBackgroundImage failed: $error');
      }
      return sourcePath;
    }
  }

  static Future<void> clearBackgroundImage(String slot) async {
    try {
      await _channel.invokeMethod<bool>(
        'clearBackgroundImage',
        <String, String>{'slot': slot},
      );
    } on MissingPluginException {
      return;
    } catch (_) {}
  }
}
