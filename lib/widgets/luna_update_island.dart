import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_updates.dart';
import 'package:luna/src/rust/api/app_update.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_surface.dart';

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
    final BuildContext navContext = navigator.context;
    if (!navContext.mounted) return;
    final LunaResolvedTheme resolved = LunaThemeScope.of(navContext);
    await prism.showFloatingDialog<void>(
      context: navContext,
      dismissible: false,
      child: LunaThemeScope(
        resolved: resolved,
        child: prism.Theme(
          data: resolved.prismTheme,
          child: _UpdateIsland(info: info, release: release),
        ),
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

  Widget _pillButton({
    required BuildContext context,
    required String label,
    required bool primary,
    required VoidCallback? onPressed,
  }) {
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final bool isLiquid =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.liquidGlass;
    final Color glassInk = LunaBackdropStyle.glassForegroundOf(context);
    final bool enabled = onPressed != null;
    final Color fill = primary
        ? (enabled
              ? scheme.primary
              : scheme.primary.withValues(alpha: 0.38))
        : (isLiquid
              ? glassInk.withValues(alpha: enabled ? 0.12 : 0.06)
              : prism.SurfaceLevel.block
                    .colorOf(scheme)
                    .withValues(alpha: enabled ? 1.0 : 0.50));
    final Color ink = primary
        ? scheme.onPrimary.withValues(alpha: enabled ? 1.0 : 0.65)
        : (isLiquid ? glassInk : scheme.onSurface).withValues(
            alpha: enabled ? 1.0 : 0.42,
          );
    return prism.PressSurface(
      fill: fill,
      shape: prism.AppShape.full,
      padding: const EdgeInsets.symmetric(vertical: 11.0, horizontal: 14.0),
      inert: !enabled,
      onPressed: onPressed == null
          ? null
          : () {
              HapticFeedback.selectionClick();
              onPressed();
            },
      child: Center(
        child: Text(
          label,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: prism.AppTextStyle.subheadline
              .of(context, emphasized: primary)
              .copyWith(color: ink),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final screenHeight = MediaQuery.sizeOf(context).height;
    final reduceMotion = MediaQuery.disableAnimationsOf(context);
    final progress = (_bytes / widget.release.size).clamp(0.0, 1.0);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final bool isLiquid =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.liquidGlass;
    final Color foreground = isLiquid
        ? LunaBackdropStyle.glassForegroundOf(context)
        : scheme.onSurface;
    final Color secondary = isLiquid
        ? foreground.withValues(alpha: 0.68)
        : scheme.onSurfaceVariant;
    final String statusText =
        _detail ??
        switch (_phase) {
          _Phase.retrying => '连接中断，正在重试…',
          _Phase.stopping => '正在暂停…',
          _Phase.paused => '下载已暂停',
          _Phase.ready => _installing ? '正在准备安装…' : '更新包已就绪',
          _ =>
            '${(progress * 100).floor()}% · ${progress >= 1 ? '正在校验' : '正在下载'}',
        };

    return PopScope(
      canPop: !_busy && !_installing,
      child: Center(
        child: ConstrainedBox(
          constraints: BoxConstraints(
            maxWidth: 400,
            maxHeight: screenHeight * .82,
          ),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 22),
            child: LunaSurface(
              level: prism.SurfaceLevel.floatingOf(scheme),
              borderRadius: prism.AppCorner.alert,
              rimIntensity: .60,
              frostStrength: .38,
              overlayStyle: LiquidGlassOverlayStyle.frosted,
              borderSide: LunaSurface.floatingBorderSideOf(
                context,
                alwaysOnPureBlack: true,
              ),
              shadows: LunaSurface.floatingShadowsOf(context, prominent: true),
              padding: const EdgeInsets.fromLTRB(22, 22, 22, 18),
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
                      style: TextStyle(color: secondary, fontSize: 13),
                    ),
                    const SizedBox(height: 15),
                    Flexible(
                      child: SingleChildScrollView(
                        child: Text(
                          _notes.isEmpty ? '此版本没有发布说明。' : _notes,
                          style: TextStyle(
                            color: foreground.withValues(alpha: 0.78),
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
                        style: TextStyle(color: secondary, fontSize: 12),
                      ),
                    ],
                    const SizedBox(height: 16),
                    AnimatedSize(
                      duration: reduceMotion
                          ? Duration.zero
                          : prism.commonDuration,
                      alignment: Alignment.topCenter,
                      curve: prism.Easing.standardDecelerate,
                      child: _phase == _Phase.offer
                          ? Row(
                              children: [
                                Expanded(
                                  child: _pillButton(
                                    context: context,
                                    label: '暂不更新',
                                    primary: false,
                                    onPressed: () => Navigator.pop(context),
                                  ),
                                ),
                                const SizedBox(width: 10),
                                Expanded(
                                  child: _pillButton(
                                    context: context,
                                    label: widget.info.canUpgrade
                                        ? '立即更新'
                                        : '前往 GitHub',
                                    primary: true,
                                    onPressed: _begin,
                                  ),
                                ),
                              ],
                            )
                          : Column(
                              crossAxisAlignment: CrossAxisAlignment.stretch,
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                prism.FadeBox(
                                  child: Text(
                                    statusText,
                                    key: ValueKey<String>(statusText),
                                    style: TextStyle(
                                      color: secondary,
                                      fontSize: 12,
                                    ),
                                  ),
                                ),
                                const SizedBox(height: 8),
                                TweenAnimationBuilder<double>(
                                  tween: Tween(end: progress),
                                  duration: reduceMotion
                                      ? Duration.zero
                                      : prism.commonDuration,
                                  curve: prism.Easing.standardDecelerate,
                                  builder: (_, value, _) =>
                                      LinearProgressIndicator(
                                        value: value,
                                        minHeight: 5,
                                        color: scheme.primary,
                                        backgroundColor: prism
                                            .SurfaceLevel.block
                                            .colorOf(scheme),
                                        borderRadius: BorderRadius.circular(
                                          2.5,
                                        ),
                                      ),
                                ),
                                const SizedBox(height: 10),
                                if (_phase == _Phase.ready)
                                  _pillButton(
                                    context: context,
                                    label: '安装更新',
                                    primary: true,
                                    onPressed: _installing ? null : _install,
                                  )
                                else
                                  Row(
                                    children: [
                                      Expanded(
                                        child: _pillButton(
                                          context: context,
                                          label: '暂停',
                                          primary: false,
                                          onPressed: _busy && !_pauseRequested
                                              ? _pause
                                              : null,
                                        ),
                                      ),
                                      const SizedBox(width: 10),
                                      Expanded(
                                        child: _pillButton(
                                          context: context,
                                          label: '继续',
                                          primary: true,
                                          onPressed: !_busy ? _begin : null,
                                        ),
                                      ),
                                    ],
                                  ),
                              ],
                            ),
                    ),
                    if (_phase == _Phase.offer && _detail != null) ...[
                      const SizedBox(height: 8),
                      Text(
                        _detail!,
                        style: TextStyle(color: scheme.error, fontSize: 12),
                      ),
                    ],
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
