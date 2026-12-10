import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_updates.dart';
import 'package:luna/src/rust/api/app_update.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';

bool _updateVisible = false;

Future<void> checkAndShowLunaUpdate(
  BuildContext context, {
  required bool manual,
}) async {
  final navigator = Navigator.of(context, rootNavigator: true);
  final info = await LunaUpdates.appInfo();
  final result = info == null
      ? const LunaUpdateCheck(error: 'unavailable')
      : await LunaUpdates.check(info, manual: manual);
  final release = result.release;
  if (result.error != null) {
    LunaDiagnostics.record(LunaEvent.updateCheckFailed);
    if (manual && context.mounted) {
      showLunaToast(context, switch (result.error) {
        'rate_limit' => 'GitHub 暂时限制了请求，请稍后再试',
        'network' => '暂时无法连接 GitHub，请稍后再试',
        'abi' => '暂时没有适配当前设备的更新包',
        'artifact' => '更新包尚未准备好，请稍后再试',
        _ => '暂时无法检查更新，请稍后再试',
      }, isError: true);
    }
    return;
  }
  if (release == null) {
    if (manual) {
      LunaDiagnostics.record(LunaEvent.current);
      if (context.mounted) showLunaToast(context, '当前已是最新版本');
    }
    return;
  }
  if (_updateVisible || info == null || !navigator.mounted) return;
  if (WidgetsBinding.instance.lifecycleState case final state?
      when state != AppLifecycleState.resumed) {
    return;
  }
  LunaDiagnostics.record(LunaEvent.updateFound);
  _updateVisible = true;
  try {
    final reducedMotion = MediaQuery.disableAnimationsOf(navigator.context);
    await navigator.push<void>(
      RawDialogRoute<void>(
        pageBuilder: (_, _, _) => _UpdateIsland(info: info, release: release),
        transitionDuration: reducedMotion
            ? Duration.zero
            : const Duration(milliseconds: 245),
        barrierColor: const Color(0x80000000),
        barrierDismissible: false,
        transitionBuilder: (context, animation, _, child) {
          final eased = animation.drive(
            CurveTween(
              curve: animation.status == AnimationStatus.reverse
                  ? Curves.easeInCubic
                  : Curves.easeOutCubic,
            ),
          );
          return FadeTransition(
            opacity: eased,
            child: ScaleTransition(
              scale: eased.drive(Tween<double>(begin: .96, end: 1)),
              child: LiquidGlassTransformScope(
                repaint: animation,
                isFastTransition: () => !animation.isCompleted,
                child: child,
              ),
            ),
          );
        },
      ),
    );
  } finally {
    _updateVisible = false;
  }
}

final _chineseNotesHeading = RegExp(r'^#{1,4}\s+.*(?:中文|更新说明)');
final _notesHeading = RegExp(r'^#{1,6}\s+');
final _notesBullet = RegExp(r'^[-*]\s+');
final _notesLink = RegExp(r'\[([^\]]+)\]\([^)]*\)');
final _notesSeparator = RegExp(r'^[-*_]{3,}$');

String _formatLunaReleaseNotes(String raw) {
  final lines = raw.replaceAll('\r', '').split('\n');
  final zhStart = lines.indexWhere(_chineseNotesHeading.hasMatch);
  return lines
      .skip(zhStart + 1)
      .map((line) {
        return line
            .trim()
            .replaceFirst(_notesHeading, '')
            .replaceFirst(_notesBullet, '• ')
            .replaceAllMapped(_notesLink, (match) => match[1]!)
            .replaceAll('**', '')
            .replaceAll('`', '');
      })
      .where((line) => !_notesSeparator.hasMatch(line))
      .join('\n')
      .trim();
}

enum _Phase { offer, downloading, stopping, retrying, paused, error, ready }

class _UpdateIsland extends StatefulWidget {
  const _UpdateIsland({required this.info, required this.release});
  final LunaAppInfo info;
  final LunaRelease release;

  @override
  State<_UpdateIsland> createState() => _UpdateIslandState();
}

class _UpdateIslandState extends State<_UpdateIsland> {
  _Phase _phase = _Phase.offer;
  int _bytes = 0;
  String? _detail;
  Timer? _ticker;
  bool _pauseRequested = false;
  bool _installing = false;
  late final String _notes = _formatLunaReleaseNotes(widget.release.notes);
  late final File _partial = widget.info.partialFile(widget.release);

  bool get _busy =>
      _phase == _Phase.downloading ||
      _phase == _Phase.stopping ||
      _phase == _Phase.retrying;

  Future<void> _refreshProgress() async {
    try {
      final bytes = await _partial.length();
      if (mounted && _busy && bytes != _bytes) setState(() => _bytes = bytes);
    } on FileSystemException {
      // No partial file until transfer begins or after it is verified and renamed.
    }
  }

  @override
  void dispose() {
    _ticker?.cancel();
    if (_busy) pauseLunaDownload(paused: true);
    super.dispose();
  }

  void _pause() {
    _pauseRequested = true;
    pauseLunaDownload(paused: true);
    setState(() => _phase = _Phase.stopping);
  }

  Future<void> _begin() async {
    if (_busy) return;
    if (!widget.info.canUpgrade) {
      try {
        await LunaUpdates.openGithub(releases: true);
      } on Exception {
        if (mounted) setState(() => _detail = '无法打开浏览器');
      }
      return;
    }
    _pauseRequested = false;
    pauseLunaDownload(paused: false);
    setState(() {
      _phase = _Phase.downloading;
      _detail = null;
    });
    unawaited(_refreshProgress());
    _ticker = Timer.periodic(
      const Duration(milliseconds: 240),
      (_) => unawaited(_refreshProgress()),
    );
    LunaDownloadStatus result;
    try {
      result = await downloadLunaUpdate(
        release: widget.release,
        cacheDir: widget.info.cacheDir,
      );
      if (mounted && result == LunaDownloadStatus.network && !_pauseRequested) {
        LunaDiagnostics.record(LunaEvent.downloadRetry);
        setState(() => _phase = _Phase.retrying);
        await Future<void>.delayed(const Duration(milliseconds: 900));
        if (mounted && !_pauseRequested) {
          setState(() => _phase = _Phase.downloading);
          result = await downloadLunaUpdate(
            release: widget.release,
            cacheDir: widget.info.cacheDir,
          );
        }
      }
      await _refreshProgress();
    } on Exception {
      result = LunaDownloadStatus.storage;
    } finally {
      _ticker?.cancel();
      _ticker = null;
    }
    if (!mounted) return;
    if (_pauseRequested || result == LunaDownloadStatus.paused) {
      LunaDiagnostics.record(LunaEvent.downloadPaused);
      setState(() => _phase = _Phase.paused);
      return;
    }
    switch (result) {
      case LunaDownloadStatus.ready:
        LunaDiagnostics.record(LunaEvent.downloadReady);
        setState(() {
          _phase = _Phase.ready;
          _bytes = widget.release.size;
        });
        await _install();
      case LunaDownloadStatus.network:
        LunaDiagnostics.record(LunaEvent.downloadOffline);
        setState(() {
          _phase = _Phase.paused;
          _detail = '连接未恢复，下载已暂停';
        });
      case LunaDownloadStatus.integrity:
      case LunaDownloadStatus.storage:
        LunaDiagnostics.record(LunaEvent.downloadFailed);
        setState(() {
          _phase = _Phase.error;
          if (result == LunaDownloadStatus.integrity) _bytes = 0;
          _detail = result == LunaDownloadStatus.integrity
              ? '更新包校验失败，请重试'
              : '无法保存更新包，请检查可用空间';
        });
      case LunaDownloadStatus.paused:
        break;
    }
  }

  Future<void> _install() async {
    if (_installing) return;
    setState(() {
      _installing = true;
      _detail = null;
    });
    String? detail;
    var needsDownload = false;
    try {
      switch (await LunaUpdates.install(widget.release)) {
        case LunaInstallResult.opened:
          LunaDiagnostics.record(LunaEvent.installerOpened);
        case LunaInstallResult.permissionDenied:
          detail = '请允许 Luna 安装未知应用';
        case LunaInstallResult.missing:
          LunaDiagnostics.record(LunaEvent.installFailed);
          needsDownload = true;
          detail = '更新包已清理，请重新下载';
        case LunaInstallResult.incompatible:
          LunaDiagnostics.record(LunaEvent.installFailed);
          detail = '更新包与当前安装不兼容';
      }
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.installFailed);
      detail = '无法打开 Android 安装器，请重试';
    }
    if (mounted) {
      setState(() {
        _installing = false;
        _detail = detail;
        if (needsDownload) {
          _phase = _Phase.error;
          _bytes = 0;
        }
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final screenHeight = MediaQuery.sizeOf(context).height;
    final reduceMotion = MediaQuery.disableAnimationsOf(context);
    final progress = (_bytes / widget.release.size).clamp(0.0, 1.0);
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    return PopScope(
      canPop: !_busy && !_installing,
      child: SafeArea(
        child: Center(
          child: ConstrainedBox(
            constraints: BoxConstraints(
              maxWidth: 400,
              maxHeight: screenHeight * .82,
            ),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 22),
              child: LiquidGlassCard(
                borderRadius: 32,
                rimIntensity: .60,
                frostStrength: .38,
                padding: const EdgeInsets.fromLTRB(22, 22, 22, 16),
                child: Material(
                  color: Colors.transparent,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Text(
                        'luna新版本更新啦！',
                        style: TextStyle(
                          fontSize: 22,
                          fontWeight: FontWeight.w600,
                          color: foreground,
                        ),
                      ),
                      const SizedBox(height: 5),
                      Text(
                        'v${widget.info.version} → v${widget.release.version}',
                        style: TextStyle(
                          color: foreground.withValues(alpha: 0.62),
                          fontSize: 13,
                        ),
                      ),
                      const SizedBox(height: 15),
                      Flexible(
                        child: SingleChildScrollView(
                          child: Text(
                            _notes.isEmpty ? '此版本没有发布说明。' : _notes,
                            style: TextStyle(
                              color: foreground.withValues(alpha: 0.76),
                              height: 1.5,
                              fontSize: 14,
                            ),
                          ),
                        ),
                      ),
                      if (!widget.info.canUpgrade) ...[
                        const SizedBox(height: 12),
                        Text(
                          '当前安装属于其他渠道。可前往 GitHub 查看发布包。',
                          style: TextStyle(
                            color: foreground.withValues(alpha: 0.56),
                            fontSize: 12,
                          ),
                        ),
                      ],
                      const SizedBox(height: 14),
                      AnimatedSize(
                        duration: reduceMotion
                            ? Duration.zero
                            : const Duration(milliseconds: 180),
                        alignment: Alignment.topCenter,
                        curve: Curves.easeOutCubic,
                        child: _phase == _Phase.offer
                            ? Row(
                                children: [
                                  Expanded(
                                    child: TextButton(
                                      onPressed: () => Navigator.pop(context),
                                      child: const Text('暂不更新'),
                                    ),
                                  ),
                                  Expanded(
                                    child: FilledButton.tonal(
                                      onPressed: _begin,
                                      child: Text(
                                        widget.info.canUpgrade
                                            ? '立即更新'
                                            : '前往 GitHub',
                                      ),
                                    ),
                                  ),
                                ],
                              )
                            : Column(
                                crossAxisAlignment: CrossAxisAlignment.stretch,
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  Text(
                                    _detail ??
                                        switch (_phase) {
                                          _Phase.retrying => '连接中断，正在重试…',
                                          _Phase.stopping => '正在暂停…',
                                          _Phase.paused => '下载已暂停',
                                          _Phase.ready =>
                                            _installing ? '正在准备安装…' : '更新包已就绪',
                                          _ =>
                                            '${(progress * 100).floor()}% · ${progress >= 1 ? '正在校验' : '正在下载'}',
                                        },
                                    style: TextStyle(
                                      color: foreground.withValues(alpha: 0.76),
                                      fontSize: 12,
                                    ),
                                  ),
                                  const SizedBox(height: 8),
                                  TweenAnimationBuilder<double>(
                                    tween: Tween(end: progress),
                                    duration: reduceMotion
                                        ? Duration.zero
                                        : const Duration(milliseconds: 180),
                                    builder: (_, value, _) =>
                                        LinearProgressIndicator(
                                          value: value,
                                          minHeight: 4,
                                          borderRadius: BorderRadius.circular(
                                            2,
                                          ),
                                        ),
                                  ),
                                  const SizedBox(height: 6),
                                  if (_phase == _Phase.ready)
                                    FilledButton.tonal(
                                      onPressed: _installing ? null : _install,
                                      child: const Text('安装更新'),
                                    )
                                  else
                                    Row(
                                      children: [
                                        Expanded(
                                          child: TextButton(
                                            onPressed: _busy && !_pauseRequested
                                                ? _pause
                                                : null,
                                            child: const Text('暂停'),
                                          ),
                                        ),
                                        Expanded(
                                          child: TextButton(
                                            onPressed: !_busy ? _begin : null,
                                            child: const Text('继续'),
                                          ),
                                        ),
                                      ],
                                    ),
                                ],
                              ),
                      ),
                      if (_phase == _Phase.offer && _detail != null)
                        Text(
                          _detail!,
                          style: TextStyle(
                            color: foreground.withValues(alpha: 0.76),
                            fontSize: 12,
                          ),
                        ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
