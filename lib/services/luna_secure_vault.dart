import 'dart:io';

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

/// Android Keystore (AES-256-GCM) secret vault channel for API keys
/// and app-private storage helpers. Never stores API keys in plain SharedPreferences
/// or JSON files.
class LunaSecureVault {
  const LunaSecureVault._();

  static const MethodChannel _channel = MethodChannel('com.luna.luna/vault');

  static Future<String?> getStorageDir() => _invoke<String?>(
    'getStorageDir',
    missingPluginValue: null,
    isValid: (path) => path?.trim().isNotEmpty == true,
  );

  static Future<int> loadAgreementVersion() => _invoke<int>(
    'loadAgreementVersion',
    missingPluginValue: 0,
    isValid: (version) => version >= 0,
  );

  static Future<bool> saveAgreementVersion(int version) => _invoke<bool>(
    'saveAgreementVersion',
    arguments: version,
    missingPluginValue: false,
  );

  static Future<({int version, String value})?> loadApiKeySet({
    required bool image,
  }) => loadSlot(image ? 'image' : 'text');

  static Future<({int version, String value})?> loadSlot(String slot) async {
    const method = 'loadApiKeySet';
    final reply = await _invoke<Map<Object?, Object?>>(
      method,
      arguments: <String, String>{'slot': slot},
      missingPluginValue: const {},
    );
    if (reply.isEmpty) return null;
    final version = reply['version'];
    final value = reply['value'];
    if (version is! int || value is! String || value.isEmpty) {
      throw _invalidReply(method);
    }
    return (version: version, value: value);
  }

  static Future<void> saveApiKeySet({
    required bool image,
    required String payload,
  }) => saveSlot(image ? 'image' : 'text', payload);

  static Future<void> saveSlot(String slot, String payload) async {
    await _invokeMutation('saveApiKeySet', <String, String>{
      'slot': slot,
      'secret': payload,
    });
  }

  static Future<LunaCacheClearResult> clearPhotoCache() async {
    const method = 'clearPhotoCache';
    final raw = await _invoke<Map<Object?, Object?>?>(
      method,
      missingPluginValue: null,
    );
    if (raw == null) {
      return const LunaCacheClearResult(deletedCount: 0, freedBytes: 0);
    }
    final deleted = raw['deletedCount'];
    final bytes = raw['freedBytes'];
    if (deleted is! int || bytes is! int) throw _invalidReply(method);
    return LunaCacheClearResult(deletedCount: deleted, freedBytes: bytes);
  }

  /// Copies a picked image into app-private permanent storage so silent cache
  /// pruning never deletes user-selected custom wallpapers.
  static Future<String> persistBackgroundImage({
    required String sourcePath,
    required String slot,
  }) => _invoke<String>(
    'persistBackgroundImage',
    arguments: <String, String>{'sourcePath': sourcePath, 'slot': slot},
    missingPluginValue: sourcePath,
    isValid: (path) => path.trim().isNotEmpty,
  );

  static Future<void> clearBackgroundImage(
    String slot, {
    String? onlyPath,
  }) async {
    await _invokeMutation('clearBackgroundImage', <String, String>{
      'slot': slot,
      'onlyPath': ?onlyPath,
    });
  }

  static Future<bool> _invokeMutation(
    String method, [
    Map<String, String>? arguments,
  ]) => _invoke<bool>(
    method,
    arguments: arguments,
    missingPluginValue: true,
    isValid: (ok) => ok,
  );

  static Future<T> _invoke<T>(
    String method, {
    Object? arguments,
    required T missingPluginValue,
    bool Function(T)? isValid,
  }) async {
    try {
      final reply = await _channel.invokeMethod<Object?>(method, arguments);
      if (reply is! T ||
          reply == null ||
          (isValid != null && !isValid(reply))) {
        throw _invalidReply(method);
      }
      return reply;
    } on MissingPluginException {
      if (Platform.isAndroid) rethrow;
      // Headless widget tests run without the native Android host.
      return missingPluginValue;
    }
  }

  static PlatformException _invalidReply(String method) => PlatformException(
    code: 'INVALID_VAULT_RESPONSE',
    message: 'Unexpected reply from $method.',
  );
}
