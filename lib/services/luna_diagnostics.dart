import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge.dart'
    show AnyhowException;
import 'package:luna/services/luna_secure_vault.dart';

enum LunaEvent {
  launch('应用', '应用已启动'),
  engineReady('应用', 'Rust 引擎已就绪'),
  engineFailed('应用', 'Rust 引擎初始化失败', warning: true),
  chatReady('对话', '回复已生成'),
  chatFailed('对话', '回复生成失败', warning: true),
  chatInterrupted('对话', '回复已中断，可重试', warning: true),
  chatUnavailable('对话', '对话服务或角色不可用', warning: true),
  chatNetworkFailed('对话', '无法连接对话服务', warning: true),
  chatTimedOut('对话', '对话请求超时', warning: true),
  chatReadFailed('对话', '读取回复中断或超时', warning: true),
  chatStreamFailed('对话', '流式回复不完整或无法解析', warning: true),
  chatInvalidResponse('对话', '对话服务返回无效回复', warning: true),
  chatEmptyReply('对话', '模型没有返回正文', warning: true),
  chatReplyTruncated('对话', '上游回复达到长度限制', warning: true),
  chatReplyFiltered('对话', '上游回复被内容过滤', warning: true),
  chatAuthFailed('对话', '对话服务鉴权失败（HTTP 401/403）', warning: true),
  chatRateLimited('对话', '对话服务限流（HTTP 429）', warning: true),
  chatClientFailed('对话', '对话请求被拒绝（HTTP 4xx）', warning: true),
  chatServerFailed('对话', '对话服务报错（HTTP 5xx）', warning: true),
  followupTriggered('对话', '触发续发回复'),
  followupTimedOut('对话', '续发回复超时', warning: true),
  voiceFailed('语音', '语音合成失败，已保留原文', warning: true),
  imageReady('图片', '图片或 GIF 已生成'),
  imageFailed('图片', '媒体生成失败', warning: true),
  mediaOpened('图片', '已打开图片预览'),
  mediaSaved('图片', '原图已保存到相册'),
  mediaSaveFailed('图片', '保存到相册失败', warning: true),
  storageFailed('存储', '会话存储操作失败', warning: true),
  vaultFailed('存储', '密钥库操作失败', warning: true),
  memoryFailed('记忆', '角色记忆操作失败', warning: true),
  memoryReadFailed('记忆', '记忆读取失败', warning: true),
  memoryWriteFailed('记忆', '记忆更新失败', warning: true),
  memoryRecallFailed('记忆', '记忆召回失败', warning: true),
  memoryObserveFailed('记忆', '私聊记忆提取失败', warning: true),
  groupMemoryObserveFailed('记忆', '群聊记忆提取失败', warning: true),
  memoryReflectFailed('记忆', '核心印象整理失败', warning: true),
  backgroundFailed('应用', '后台操作失败', warning: true),
  current('更新', '当前版本已是最新'),
  updateFound('更新', '发现新版本'),
  updateCheckFailed('更新', '检查更新失败', warning: true),
  downloadRetry('更新', '下载连接中断，正在重试', warning: true),
  downloadPaused('更新', '下载已暂停'),
  downloadOffline('更新', '连接未恢复，下载已自动暂停', warning: true),
  downloadFailed('更新', '下载或校验失败', warning: true),
  downloadReady('更新', '更新包已校验'),
  installerOpened('更新', '已打开系统安装器'),
  installFailed('更新', '更新包无法覆盖安装', warning: true);

  const LunaEvent(this.category, this.label, {this.warning = false});
  final String category;
  final String label;
  final bool warning;
}

typedef LunaLogEntry = ({
  DateTime time,
  LunaEvent event,
  int? statusCode,
  int? latencyMs,
  String? detail,
});

/// Bounded, app-private diagnostics. Free-form details are reserved for local
/// memory history errors. Provider responses are classified by event only.
class LunaDiagnostics {
  LunaDiagnostics._();
  static const int _limit = 240;
  static const Duration _retention = Duration(days: 7);
  static final _entries = ValueNotifier<List<LunaLogEntry>>(const []);
  static File? _file;
  static Timer? _saveTimer;
  static Future<void> _writes = Future<void>.value();
  static Future<void>? _loading;
  static int _clearGeneration = 0;

  static ValueListenable<List<LunaLogEntry>> get entries => _entries;

  static Future<void> initialize() => _loading ??= _load();

  static bool _isRecent(LunaLogEntry entry, DateTime now) =>
      !entry.time.isBefore(now.subtract(_retention)) &&
      !entry.time.isAfter(now);

  static void _publish(Iterable<LunaLogEntry> entries) {
    final now = DateTime.now();
    _entries.value = List.unmodifiable(
      entries.where((entry) => _isRecent(entry, now)).take(_limit),
    );
  }

  static Future<void> _load() async {
    final generation = _clearGeneration;
    try {
      final directory = await LunaSecureVault.getStorageDir();
      if (directory == null) return;
      final file = _file = File(
        '$directory${Platform.pathSeparator}diagnostics.json',
      );
      if (await file.exists() && await file.length() <= 64 * 1024) {
        final old = jsonDecode(await file.readAsString());
        if (old is! List<dynamic>) return;
        final entries = <LunaLogEntry>[];
        for (final row in old.whereType<List<dynamic>>()) {
          if (row.length < 2 || row[0] is! int || row[1] is! String) continue;
          final event = LunaEvent.values
              .where((event) => event.name == row[1])
              .firstOrNull;
          if (event != null) {
            entries.add((
              time: DateTime.fromMillisecondsSinceEpoch(row[0] as int),
              event: event,
              statusCode: row.length > 2 ? _statusCode(row[2]) : null,
              latencyMs: row.length > 3 ? _latency(row[3]) : null,
              detail: row.length > 4 && row[4] is String
                  ? _localDetail(row[4] as String)
                  : null,
            ));
          }
        }
        if (generation == _clearGeneration) {
          _publish([..._entries.value, ...entries]);
        }
      }
    } on Exception {
      // Diagnostic persistence cannot block application startup or chat.
    } finally {
      _scheduleSave();
    }
  }

  // Match fixed transport messages. Provider-supplied text never enters the log.
  static LunaEvent chatFailureFor(int status, String detail) =>
      switch (status) {
        401 || 403 => LunaEvent.chatAuthFailed,
        429 => LunaEvent.chatRateLimited,
        >= 400 && < 500 => LunaEvent.chatClientFailed,
        >= 500 && < 600 => LunaEvent.chatServerFailed,
        _ => switch (detail) {
          '连接超时，请检查网络或代理' => LunaEvent.chatTimedOut,
          '网络连接失败，请检查 API 地址和网络' ||
          'API 域名解析到受限地址，请检查代理 DNS 设置' ||
          '无法解析 API 域名，请检查网络和代理 DNS' ||
          '代理返回了虚拟地址，备用解析失败' => LunaEvent.chatNetworkFailed,
          '读取响应失败' => LunaEvent.chatReadFailed,
          '上游流式回复不完整或无法解析' ||
          '上游流式单行超出大小限制' ||
          '上游流式事件超出大小限制' ||
          '无法解析上游流式回复' ||
          '上游流式回复返回错误' ||
          '上游流式回复不完整' ||
          '上游流式回复为空' => LunaEvent.chatStreamFailed,
          '上游回复达到长度限制' => LunaEvent.chatReplyTruncated,
          '上游回复被内容过滤' => LunaEvent.chatReplyFiltered,
          '模型返回内容为空' => LunaEvent.chatEmptyReply,
          '上游对话服务返回错误' ||
          '未能从上游响应解析回复文本' ||
          '非有效 JSON 响应' ||
          '响应体积超出 2 MiB 限制' => LunaEvent.chatInvalidResponse,
          '请求已取消' => LunaEvent.chatInterrupted,
          _ => LunaEvent.chatFailed,
        },
      };

  static int? _statusCode(Object? value) =>
      value is int && value >= 100 && value <= 599 ? value : null;

  static int? _latency(Object? value) =>
      value is int && value >= 0 ? value : null;

  static String _localDetail(String message) => String.fromCharCodes(
    message.replaceAll(RegExp(r'[\x00-\x1f\x7f]+'), ' ').runes.take(160),
  );

  // Never include model output, serde excerpts or credentials in diagnostics.
  static String? memoryFailureReason(Object error) {
    final cause = switch (error) {
      String message => message,
      AnyhowException(:final message) => message,
      _ => '',
    };
    if (cause.startsWith('整理模型返回的格式无效')) return '模型响应格式无效';
    if (cause.startsWith('记忆模型请求失败：')) return '模型请求失败';
    if (cause.startsWith('本地记忆读写失败：')) return '本地记忆读写失败';
    if (cause.startsWith('核心印象')) return '核心印象依据校验失败';
    return null;
  }

  static void recordMemoryHistoryFailure(Object error) {
    final cause = switch (error) {
      String message => message,
      AnyhowException(:final message) => message,
      StateError(:final message) => message,
      FileSystemException(:final osError) => osError?.message ?? '文件系统错误',
      _ => error.runtimeType.toString(),
    };
    _record(LunaEvent.memoryFailed, detail: _localDetail(cause));
  }

  static String? cacheHitSummary(int? cachedTokens, int? totalTokens) {
    if (cachedTokens == null || totalTokens == null || totalTokens <= 0) {
      return null;
    }
    final clamped = cachedTokens.clamp(0, totalTokens);
    final pct = (clamped * 100) ~/ totalTokens;
    return '缓存命中 $clamped/$totalTokens ($pct%)';
  }

  static String? promptSendSummary(int? turns, int? bubbles, bool? trimmed) {
    if (turns == null || bubbles == null) return null;
    final trimLabel = trimmed == null ? '' : ' · 裁剪=${trimmed ? "是" : "否"}';
    return '$turns轮/$bubbles气泡$trimLabel';
  }

  static String? combineDetails(Iterable<String?> parts) {
    final items = [
      for (final part in parts)
        if (part != null && part.isNotEmpty) part,
    ];
    return items.isEmpty ? null : items.join(' · ');
  }

  static void record(
    LunaEvent event, {
    int? statusCode,
    int? latencyMs,
    String? detail,
  }) => _record(
    event,
    statusCode: statusCode,
    latencyMs: latencyMs,
    detail: detail != null ? _localDetail(detail) : null,
  );

  static void _record(
    LunaEvent event, {
    int? statusCode,
    int? latencyMs,
    String? detail,
  }) {
    _publish([
      (
        time: DateTime.now(),
        event: event,
        statusCode: _statusCode(statusCode),
        latencyMs: _latency(latencyMs),
        detail: detail,
      ),
      ..._entries.value,
    ]);
    _scheduleSave();
  }

  static void prune() {
    _publish(_entries.value);
    _scheduleSave();
  }

  static Future<void> clear() async {
    _clearGeneration++;
    _entries.value = const [];
    await initialize();
    await flush();
  }

  static void _scheduleSave() {
    if (_file != null) {
      _saveTimer ??= Timer(
        const Duration(seconds: 1),
        () => unawaited(flush()),
      );
    }
  }

  static Future<void> flush() {
    _saveTimer?.cancel();
    _saveTimer = null;
    final file = _file;
    if (file == null) return Future<void>.value();
    final snapshot = _entries.value;
    return _writes = _writes.then((_) async {
      try {
        final temporary = File('${file.path}.tmp');
        await temporary.writeAsString(
          jsonEncode([
            for (final entry in snapshot)
              [
                entry.time.millisecondsSinceEpoch,
                entry.event.name,
                entry.statusCode,
                entry.latencyMs,
                if (entry.detail != null) entry.detail,
              ],
          ]),
        );
        await temporary.rename(file.path);
      } on FileSystemException {
        // The current session remains readable if app-private storage is full.
      }
    });
  }
}

void runLunaDetached(Future<dynamic> task, LunaEvent failure) {
  unawaited(
    task.then<void>(
      (_) {},
      onError: (Object error, StackTrace trace) {
        LunaDiagnostics.record(
          failure,
          detail: switch (failure) {
            LunaEvent.memoryObserveFailed ||
            LunaEvent.groupMemoryObserveFailed ||
            LunaEvent.memoryReflectFailed =>
              LunaDiagnostics.memoryFailureReason(error),
            _ => null,
          },
        );
      },
    ),
  );
}
