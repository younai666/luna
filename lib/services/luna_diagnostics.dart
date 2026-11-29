import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:luna/services/luna_secure_vault.dart';

enum LunaEvent {
  launch('应用', '应用已启动'),
  engineReady('应用', 'Rust 引擎已就绪'),
  engineFailed('应用', 'Rust 引擎初始化失败', warning: true),
  chatReady('对话', '回复已生成'),
  chatFailed('对话', '回复生成失败', warning: true),
  imageReady('图片', '图片或 GIF 已生成'),
  imageFailed('图片', '媒体生成失败', warning: true),
  mediaOpened('图片', '已打开图片预览'),
  mediaSaved('图片', '原图已保存到相册'),
  mediaSaveFailed('图片', '保存到相册失败', warning: true),
  storageFailed('存储', '会话存储操作失败', warning: true),
  vaultFailed('存储', '密钥库操作失败', warning: true),
  memoryFailed('记忆', '角色记忆操作失败', warning: true),
  compactionFailed('对话', '上下文整理失败', warning: true),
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

typedef LunaLogEntry = ({DateTime time, LunaEvent event});

/// Bounded, app-private diagnostics. Callers can only record known events, so
/// provider payloads, credentials, media names and paths cannot enter this log.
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
          if (row.length != 2 || row[0] is! int || row[1] is! String) continue;
          final event = LunaEvent.values
              .where((event) => event.name == row[1])
              .firstOrNull;
          if (event != null) {
            entries.add((
              time: DateTime.fromMillisecondsSinceEpoch(row[0] as int),
              event: event,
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

  static void record(LunaEvent event) {
    _publish([(time: DateTime.now(), event: event), ..._entries.value]);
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
              [entry.time.millisecondsSinceEpoch, entry.event.name],
          ]),
        );
        await temporary.rename(file.path);
      } on FileSystemException {
        // The current session remains readable if app-private storage is full.
      }
    });
  }
}
