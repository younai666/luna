import 'dart:async';
import 'dart:io' show Platform;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_secure_vault.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_surface.dart';

/// The chat screen is mounted only after the current agreement is recorded.
class LunaStartupAgreement extends StatefulWidget {
  const LunaStartupAgreement({super.key, required this.child, this.onEnter});

  static const int version = 1;

  final Widget child;
  final VoidCallback? onEnter;

  @override
  State<LunaStartupAgreement> createState() => _LunaStartupAgreementState();
}

class _LunaStartupAgreementState extends State<LunaStartupAgreement>
    with SingleTickerProviderStateMixin {
  static const int _countdownSeconds = 3;
  static const _sections = [
    (
      '我只是个空壳框架：',
      'Luna 本身不内置任何模型，也不提供聊天服务——没接 API 之前，我连“你好”都不会回。所有对话与生成能力均由你自行接入的第三方或本地接口提供。',
    ),
    (
      '数据在本地，账单找厂商：',
      '聊天记录、人设与密钥只存在你手机本地，请求直连你自己填的服务商。我们连云端服务器都没买，想偷看也没地方存；调用费用与隐私条款以你选的接口方为准。',
    ),
    (
      '内容与合规自负：',
      'AI 偶尔会一本正经地胡说八道，生成内容不代表本应用立场，也不构成医疗、法律或投资建议。请合法合规使用，因接入模型及生成内容产生的责任由你自行承担。',
    ),
  ];

  late final AnimationController _motion = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 260),
    reverseDuration: const Duration(milliseconds: 180),
  );
  Timer? _countdown;
  int? _secondsLeft;
  bool _entered = false;
  bool _busy = false;
  bool _saveFailed = false;

  @override
  void initState() {
    super.initState();
    unawaited(_checkVersion());
  }

  Future<void> _checkVersion() async {
    var acceptedVersion = 0;
    try {
      acceptedVersion = await LunaSecureVault.loadAgreementVersion();
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
    }
    if (!mounted) return;
    if (acceptedVersion == LunaStartupAgreement.version) {
      _enter();
      return;
    }
    if (Platform.isAndroid) await LunaRustBridge.ensureAppearanceReady();
    if (!mounted) return;
    setState(() => _secondsLeft = _countdownSeconds);
    if (MediaQuery.disableAnimationsOf(context)) {
      _motion.value = 1;
    } else {
      _motion.forward();
    }
    _countdown = Timer.periodic(const Duration(seconds: 1), (timer) {
      final left = _countdownSeconds - timer.tick;
      if (left <= 0) timer.cancel();
      setState(() => _secondsLeft = left.clamp(0, _countdownSeconds));
    });
  }

  void _enter() {
    setState(() => _entered = true);
    widget.onEnter?.call();
  }

  Future<void> _accept() async {
    if (_busy || _secondsLeft != 0) return;
    setState(() {
      _busy = true;
      _saveFailed = false;
    });
    var saved = false;
    try {
      saved = await LunaSecureVault.saveAgreementVersion(
        LunaStartupAgreement.version,
      );
    } catch (_) {
      // Keep the agreement open when the platform cannot commit the record.
    }
    if (!mounted) return;
    if (!saved) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      setState(() {
        _busy = false;
        _saveFailed = true;
      });
      return;
    }
    if (!MediaQuery.disableAnimationsOf(context)) {
      try {
        await _motion.reverse().orCancel;
      } on TickerCanceled {
        return;
      }
    }
    if (mounted) _enter();
  }

  void _decline() {
    if (_busy) return;
    setState(() => _busy = true);
    _countdown?.cancel();
    unawaited(SystemNavigator.pop());
  }

  @override
  void dispose() {
    _countdown?.cancel();
    _motion.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    if (_entered) return widget.child;
    final seconds = _secondsLeft;
    return PopScope(
      canPop: false,
      child: Scaffold(body: seconds == null ? null : _presentation(seconds)),
    );
  }

  Widget _presentation(int seconds) => LunaPageBackdrop(
    isChat: true,
    child: Builder(
      builder: (context) {
        final bool isStandard =
            LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
        final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
        return Stack(
          fit: StackFit.expand,
          children: [
            ModalBarrier(
              dismissible: false,
              color: isStandard ? scheme.modalScrim : const Color(0x18000000),
            ),
            SafeArea(
              child: LiquidGlassTransformScope(
                repaint: _motion,
                child: FadeTransition(
                  opacity: _motion.drive(CurveTween(curve: Curves.easeOut)),
                  child: ScaleTransition(
                    scale: _motion.drive(
                      Tween<double>(begin: 0.95, end: 1).chain(
                        CurveTween(curve: const Cubic(0.18, 0.94, 0.30, 1.08)),
                      ),
                    ),
                    child: _dialog(context, seconds),
                  ),
                ),
              ),
            ),
          ],
        );
      },
    ),
  );

  Widget _dialog(BuildContext context, int seconds) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color bodyColor = isStandard
        ? scheme.onSurface.withValues(alpha: 0.88)
        : foreground.withAlpha(0xE5);
    final Color accent = isStandard
        ? scheme.primary
        : Theme.of(context).colorScheme.primary;
    final Color onAccent = isStandard
        ? scheme.onPrimary
        : LunaColors.onFill(accent);
    final Color disabledFill = isStandard
        ? (scheme.brightness == Brightness.dark
              ? scheme.surfaceContainerHighest
              : scheme.surfaceContainerHigh)
        : foreground.withAlpha(0x16);
    final Color disabledInk = isStandard
        ? scheme.onSurfaceVariant
        : foreground.withAlpha(0xAA);
    final bool ready = seconds == 0;
    final bool canAccept = ready && !_busy;

    final Widget content = Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Semantics(
          header: true,
          child: Text(
            '先说好再进门',
            textAlign: TextAlign.center,
            style: TextStyle(
              color: foreground,
              fontSize: 21,
              fontWeight: FontWeight.w700,
            ),
          ),
        ),
        const SizedBox(height: 14),
        Flexible(
          child: SingleChildScrollView(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: 10,
              children: [
                for (final (lead, body) in _sections)
                  Text.rich(
                    TextSpan(
                      children: [
                        TextSpan(
                          text: lead,
                          style: TextStyle(
                            color: foreground,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                        TextSpan(text: body),
                      ],
                    ),
                    style: TextStyle(
                      color: bodyColor,
                      fontSize: 14,
                      height: 1.5,
                    ),
                  ),
              ],
            ),
          ),
        ),
        if (_saveFailed)
          Padding(
            padding: const EdgeInsets.only(top: 10),
            child: Semantics(
              liveRegion: true,
              child: Text(
                '暂时无法保存同意记录，请重试。',
                style: TextStyle(
                  color: lunaSettingsErrorColor(context),
                  fontSize: 13,
                ),
              ),
            ),
          ),
        const SizedBox(height: 18),
        Semantics(
          button: true,
          enabled: canAccept,
          child: prism.PressSurface(
            fill: ready ? accent : disabledFill,
            shape: prism.AppShape.full,
            inert: !canAccept,
            showsHover: canAccept,
            onPressed: canAccept
                ? () {
                    HapticFeedback.selectionClick();
                    _accept();
                  }
                : null,
            child: SizedBox(
              height: 46,
              child: Center(
                child: Text(
                  ready ? '同意并进入' : '同意并进入 (${seconds}s)',
                  style: TextStyle(
                    color: ready ? onAccent : disabledInk,
                    fontSize: 15,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
            ),
          ),
        ),
        const SizedBox(height: 6),
        Semantics(
          button: true,
          enabled: !_busy,
          child: prism.PressSurface(
            fill: const Color(0x00000000),
            shape: prism.AppShape.full,
            inkColor: foreground,
            inert: _busy,
            showsHover: !_busy,
            onPressed: _busy
                ? null
                : () {
                    HapticFeedback.selectionClick();
                    _decline();
                  },
            child: SizedBox(
              height: 42,
              child: Center(
                child: Text(
                  '不同意并退出',
                  style: TextStyle(
                    color: isStandard
                        ? scheme.onSurfaceVariant
                        : foreground.withAlpha(0xAE),
                    fontSize: 14,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ),
            ),
          ),
        ),
      ],
    );

    return Dialog(
      backgroundColor: Colors.transparent,
      elevation: 0,
      insetPadding: const EdgeInsets.symmetric(horizontal: 20, vertical: 12),
      constraints: const BoxConstraints(maxWidth: 384),
      child: isStandard
          ? LunaSurface(
              level: prism.SurfaceLevel.floatingOf(scheme),
              borderRadius: prism.AppCorner.xxl,
              borderSide: LunaSurface.floatingBorderSideOf(
                context,
                alwaysOnPureBlack: true,
              ),
              shadows: LunaSurface.floatingShadowsOf(context, prominent: true),
              padding: const EdgeInsets.fromLTRB(22, 22, 22, 14),
              child: content,
            )
          : LiquidGlassCard(
              borderRadius: 29,
              rimAngleRad: 0.32,
              padding: const EdgeInsets.fromLTRB(20, 19, 20, 8),
              child: content,
            ),
    );
  }
}
