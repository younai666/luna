import 'dart:io';

import 'package:flutter/services.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/app_update.dart';

class LunaAppInfo {
  const LunaAppInfo({
    required this.version,
    required this.abis,
    required this.cacheDir,
    required this.canUpgrade,
  });
  final String version;
  final List<String> abis;
  final String cacheDir;
  final bool canUpgrade;

  File partialFile(LunaRelease release) =>
      File('$cacheDir${Platform.pathSeparator}${release.apkName}.part');
}

enum LunaInstallResult { opened, permissionDenied, missing, incompatible }

class LunaUpdates {
  LunaUpdates._();
  static const repo = 'https://github.com/younai666/luna';
  static const _channel = MethodChannel('com.luna.luna/update');
  static LunaAppInfo? _info;
  static Future<LunaUpdateCheck>? _checking;

  static Future<LunaAppInfo?> appInfo() async {
    if (_info != null) return _info;
    try {
      final data = await _channel.invokeMapMethod<String, Object?>('appInfo');
      if (data == null) return null;
      return _info = LunaAppInfo(
        version: data['version'] as String,
        abis: (data['abis'] as List<Object?>).cast<String>(),
        cacheDir: data['cacheDir'] as String,
        canUpgrade: data['canUpgradeFromGithub'] == true,
      );
    } on Exception {
      return null;
    }
  }

  static Future<LunaUpdateCheck> check(
    LunaAppInfo info, {
    required bool manual,
  }) => _checking ??= _check(
    info,
    manual: manual,
  ).whenComplete(() => _checking = null);

  static Future<LunaUpdateCheck> _check(
    LunaAppInfo info, {
    required bool manual,
  }) async {
    try {
      await LunaRustBridge.ensureInitialized();
      return await checkLunaUpdate(
        installedVersion: info.version,
        abis: info.abis,
        cacheDir: info.cacheDir,
        manual: manual,
      );
    } on Exception {
      return const LunaUpdateCheck(error: 'unavailable');
    }
  }

  static Future<void> openGithub({bool releases = false}) =>
      _channel.invokeMethod<void>('openRepo', releases);
  static Future<LunaInstallResult> install(LunaRelease release) async {
    final status = await _channel.invokeMethod<String>(
      'installUpdate',
      release.apkName,
    );
    return switch (status) {
      'opened' => LunaInstallResult.opened,
      'permissionDenied' => LunaInstallResult.permissionDenied,
      'missing' => LunaInstallResult.missing,
      'incompatible' => LunaInstallResult.incompatible,
      _ => throw StateError('Unexpected Luna install result'),
    };
  }
}
