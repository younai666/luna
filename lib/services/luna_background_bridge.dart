import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:isolate';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

/// Notification permission state reported by Android 13+ / pre-13 host.
@immutable
class LunaNotificationPermissionStatus {
  const LunaNotificationPermissionStatus({
    required this.granted,
    required this.canRequest,
    required this.shouldShowRationale,
  });

  final bool granted;
  final bool canRequest;
  final bool shouldShowRationale;
}

/// Live or recently finished detached background job snapshot from Android.
@immutable
class LunaNativeDetachedJob {
  const LunaNativeDetachedJob({
    required this.jobId,
    required this.status,
    this.kind,
    this.cardId,
    this.conversationId,
    this.replyTurnId,
    this.error,
    this.createdAtMs = 0,
    this.readyToTypeMs,
  });

  final String jobId;
  final String status;
  final String? kind;
  final String? cardId;
  final String? conversationId;
  final String? replyTurnId;
  final String? error;
  final int createdAtMs;
  final int? readyToTypeMs;

  bool get isRunning => status == 'running' || status == 'pending';
  bool get isCompleted => status == 'completed';
  bool get isFailed => status == 'failed';

  static LunaNativeDetachedJob? fromMap(Map<Object?, Object?> raw) {
    final String jobId =
        (raw['jobId'] as String? ?? raw['job_id'] as String? ?? '').trim();
    if (jobId.isEmpty) return null;
    final String status = (raw['status'] as String? ?? 'running').trim();
    return LunaNativeDetachedJob(
      jobId: jobId,
      status: status.isEmpty ? 'running' : status,
      kind: (raw['kind'] as String?)?.trim(),
      cardId: (raw['cardId'] as String? ?? raw['card_id'] as String?)?.trim(),
      conversationId:
          (raw['conversationId'] as String? ??
                  raw['conversation_id'] as String?)
              ?.trim(),
      replyTurnId:
          (raw['replyTurnId'] as String? ?? raw['reply_turn_id'] as String?)
              ?.trim(),
      error: (raw['error'] as String? ?? raw['errorMessage'] as String?)
          ?.trim(),
      createdAtMs: (raw['createdAtMs'] as int?) ?? 0,
      readyToTypeMs: raw['readyToTypeMs'] as int?,
    );
  }
}

/// Bridges Flutter UI & chat engine with Android's `com.luna.luna/background`
/// native MethodChannel (detached shortService execution, proactive scheduling,
/// notification deep-links, permissions, and OEM battery optimization guidance).
class LunaBackgroundBridge {
  const LunaBackgroundBridge._();

  static const MethodChannel _channel = MethodChannel(
    'com.luna.luna/background',
  );

  static bool _handlerRegistered = false;
  static void Function(String cardId)? onNotificationDeepLink;
  static VoidCallback? onGroupNotificationDeepLink;
  static ValueChanged<String>? onGroupProactiveUpdated;
  static void Function(LunaNativeDetachedJob job)? onDetachedJobUpdated;

  /// Test override allowing widget/unit tests to simulate Android detached
  /// execution or verify MethodChannel interactions without a real device.
  @visibleForTesting
  static bool? isAndroidOverride;

  static bool get _isAndroid => isAndroidOverride ?? Platform.isAndroid;

  /// Whether native Android detached `shortService` execution is available.
  static bool get isDetachedExecutionAvailable => _isAndroid;

  static void ensureHandlerRegistered() {
    if (_handlerRegistered) return;
    _handlerRegistered = true;
    _channel.setMethodCallHandler((MethodCall call) async {
      switch (call.method) {
        case 'onNotificationDeepLink':
          final cardId = (call.arguments as String?)?.trim();
          if (cardId != null && cardId.isNotEmpty) {
            onNotificationDeepLink?.call(cardId);
          }
          return null;
        case 'onGroupNotificationDeepLink':
          onGroupNotificationDeepLink?.call();
          return null;
        case 'onGroupProactiveUpdated':
          final groupId = call.arguments as String?;
          if (groupId != null && groupId.isNotEmpty) {
            onGroupProactiveUpdated?.call(groupId);
          }
          return null;
        case 'onDetachedJobUpdated':
          if (call.arguments is Map<Object?, Object?>) {
            final job = LunaNativeDetachedJob.fromMap(
              call.arguments as Map<Object?, Object?>,
            );
            if (job != null) {
              onDetachedJobUpdated?.call(job);
            }
          }
          return null;
        default:
          return null;
      }
    });
  }

  @visibleForTesting
  static void resetForTest() {
    isAndroidOverride = null;
    onNotificationDeepLink = null;
    onGroupNotificationDeepLink = null;
    onGroupProactiveUpdated = null;
    onDetachedJobUpdated = null;
  }

  /// Reports which role chat screen is currently visible in the foreground
  /// so Android suppresses notifications for that role and clears old ones.
  static Future<void> setActiveForegroundRole(String? cardId) async {
    await _invoke<Object?>(
      'setActiveForegroundRole',
      arguments: cardId,
      fallback: null,
    );
  }

  static Future<void> clearRoleNotification(String cardId) async {
    await _invoke<Object?>(
      'clearRoleNotification',
      arguments: cardId,
      fallback: null,
    );
  }

  static Future<void> trimRoleNotificationDelivery(
    String eventId, {
    required int keepThroughMs,
  }) => _invoke<void>(
    'trimRoleNotificationDelivery',
    arguments: {'eventId': eventId, 'keepThroughMs': keepThroughMs},
    fallback: null,
  );

  static Future<String?> consumeInitialDeepLink() async {
    final result = await _invoke<String?>(
      'consumeInitialDeepLink',
      fallback: null,
    );
    final trimmed = result?.trim();
    return (trimmed == null || trimmed.isEmpty) ? null : trimmed;
  }

  static Future<String?> consumeGroupDeepLink() =>
      _invoke<String?>('consumeGroupDeepLink', fallback: null);

  static Future<void> setActiveForegroundGroup(String? groupId) =>
      _invoke<void>(
        'setActiveForegroundGroup',
        arguments: groupId,
        fallback: null,
      );

  static Future<void> clearGroupNotification(String groupId) => _invoke<void>(
    'clearGroupNotification',
    arguments: groupId,
    fallback: null,
  );

  static Future<void> syncGroupProactiveSchedule(String groupId) =>
      _invoke<void>(
        'syncGroupProactiveSchedule',
        arguments: groupId,
        fallback: null,
      );

  /// Submits a detached chat reply or image generation job to Android's
  /// `shortService` + Rust JNI runner. Returns `null` when running in a
  /// headless/non-Android environment without the native host channel.
  static Future<LunaNativeDetachedJob?> submitDetachedJob(
    Map<String, Object?> jobPayload, {
    required bool Function() isCurrent,
  }) async {
    if (!_isAndroid) return null;
    try {
      final payload = await Isolate.run(
        () => utf8.encode(jsonEncode(jobPayload)),
      );
      if (!isCurrent()) return null;
      final raw = await _channel.invokeMethod<Object?>('submitDetachedJob', {
        'jobId': jobPayload['job_id'],
        'payload': payload,
      });
      if (raw is Map<Object?, Object?>) {
        return LunaNativeDetachedJob.fromMap(raw);
      }
      return null;
    } on MissingPluginException {
      return null;
    }
  }

  static Future<void> cancelDetachedJob(String jobId) =>
      _invoke<void>('cancelDetachedJob', arguments: jobId, fallback: null);

  static Future<void> discardPreparedDetachedMedia(String jobId) =>
      _invoke<void>(
        'discardPreparedDetachedMedia',
        arguments: jobId,
        fallback: null,
      );

  static Future<LunaNativeDetachedJob?> getDetachedJobStatus(
    String jobId,
  ) async {
    final raw = await _invoke<Map<Object?, Object?>?>(
      'getDetachedJobStatus',
      arguments: jobId,
      fallback: null,
    );
    if (raw == null) return null;
    return LunaNativeDetachedJob.fromMap(raw);
  }

  static Future<List<LunaNativeDetachedJob>> listActiveDetachedJobs() async {
    final raw = await _invoke<List<Object?>?>(
      'listActiveDetachedJobs',
      fallback: const <Object?>[],
    );
    if (raw == null || raw.isEmpty) return const <LunaNativeDetachedJob>[];
    return [
      for (final item in raw)
        if (item is Map<Object?, Object?>) ?LunaNativeDetachedJob.fromMap(item),
    ];
  }

  static Future<void> syncProactiveSchedule({
    required String cardId,
    required bool enabled,
    int? nextWakeEpochMs,
  }) async {
    await _invoke<Object?>(
      'syncProactiveSchedule',
      arguments: <String, Object?>{
        'cardId': cardId,
        'enabled': enabled,
        'nextWakeEpochMs': nextWakeEpochMs,
      },
      fallback: null,
    );
  }

  static Future<void> syncAllProactiveSchedules() async {
    await _invoke<Object?>('syncAllProactiveSchedules', fallback: null);
  }

  static Future<LunaNotificationPermissionStatus>
  getNotificationPermissionStatus() async {
    final raw = await _invoke<Map<Object?, Object?>?>(
      'getNotificationPermissionStatus',
      fallback: null,
    );
    if (raw == null) {
      return const LunaNotificationPermissionStatus(
        granted: true,
        canRequest: false,
        shouldShowRationale: false,
      );
    }
    return LunaNotificationPermissionStatus(
      granted: raw['granted'] == true,
      canRequest: raw['canRequest'] == true,
      shouldShowRationale: raw['shouldShowRationale'] == true,
    );
  }

  static Future<bool> requestNotificationPermission() =>
      _invoke<bool>('requestNotificationPermission', fallback: true);

  static Future<bool> getExactAlarmPermissionStatus() =>
      _invoke<bool>('getExactAlarmPermissionStatus', fallback: true);

  static Future<bool> openExactAlarmSettings() =>
      _invoke<bool>('openExactAlarmSettings', fallback: false);

  static Future<bool> isIgnoringBatteryOptimizations() =>
      _invoke<bool>('isIgnoringBatteryOptimizations', fallback: true);

  /// Opens the system exemption prompt or application details as appropriate.
  static Future<bool> openBatteryPermissionSettings() =>
      _invoke<bool>('openBatteryPermissionSettings', fallback: false);

  static Future<bool> isEnhancedKeepaliveEnabled() =>
      _invoke<bool>('isEnhancedKeepaliveEnabled', fallback: false);

  static Future<bool> deferReflection(String cardId) async =>
      await _channel.invokeMethod<bool>('deferReflection', cardId) == true;

  static Future<bool> setEnhancedKeepaliveEnabled(bool enabled) =>
      _invoke<bool>(
        'setEnhancedKeepaliveEnabled',
        arguments: enabled,
        fallback: enabled,
      );

  static Future<T> _invoke<T>(
    String method, {
    Object? arguments,
    required T fallback,
  }) async {
    if (!_isAndroid) return fallback;
    try {
      final result = await _channel.invokeMethod<Object?>(method, arguments);
      if (result is T) return result;
      return fallback;
    } on MissingPluginException {
      return fallback;
    }
  }
}
