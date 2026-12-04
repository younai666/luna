import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_background_bridge.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_glass_switch.dart';
import 'package:luna/widgets/luna_icons.dart';

/// Minimalist secondary screen for 「特殊 → AI主动发消息」.
///
/// All per-role toggles and optional enhanced keepalive mode default to OFF
/// to guarantee explicit user consent and zero surprise BYOK API spending.
class ProactiveSettingsScreen extends StatefulWidget {
  const ProactiveSettingsScreen({super.key});

  static const Key screenKey = Key('luna_proactive_settings_screen');
  static const Key backButtonKey = Key('luna_proactive_settings_back');
  static const Key notificationRowKey = Key('luna_proactive_notification_row');
  static const Key batteryRowKey = Key('luna_proactive_battery_row');
  static const Key batteryGuideKey = Key('luna_proactive_battery_guide');
  static const Key keepaliveSwitchKey = Key('luna_proactive_keepalive_switch');

  static Key roleSwitchKey(String cardId) =>
      ValueKey<String>('luna_proactive_role_switch_$cardId');

  @override
  State<ProactiveSettingsScreen> createState() =>
      _ProactiveSettingsScreenState();
}

class _ProactiveSettingsScreenState extends State<ProactiveSettingsScreen>
    with SingleTickerProviderStateMixin, WidgetsBindingObserver {
  final ScrollController _scrollController = ScrollController();
  late final AnimationController _batteryChevron = AnimationController(
    vsync: this,
    value: 0.0,
  );

  LunaNotificationPermissionStatus _notifStatus =
      const LunaNotificationPermissionStatus(
        granted: true,
        canRequest: false,
        shouldShowRationale: false,
      );
  LunaBatteryOptimizationGuideInfo _batteryGuide =
      const LunaBatteryOptimizationGuideInfo(
        romFamily: 'android',
        manufacturer: 'Android',
        isIgnoringBattery: true,
        hasOemAutostartScreen: false,
      );
  bool _enhancedKeepalive = false;
  bool _batteryExpanded = false;
  final Set<String> _busyCardIds = <String>{};
  bool _togglingKeepalive = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    unawaited(_refreshAll());
  }

  @override
  void dispose() {
    dismissLunaToast();
    WidgetsBinding.instance.removeObserver(this);
    _batteryChevron.dispose();
    _scrollController.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      unawaited(_refreshSystemStatuses());
    }
  }

  Future<void> _refreshAll() async {
    await Future.wait<void>(<Future<void>>[
      LunaRustBridge.loadProactiveConfigs().then((_) {}),
      _refreshSystemStatuses(),
    ]);
  }

  Future<void> _refreshSystemStatuses() async {
    final results = await (
      LunaBackgroundBridge.getNotificationPermissionStatus(),
      LunaBackgroundBridge.getBatteryOptimizationGuideInfo(),
      LunaBackgroundBridge.isEnhancedKeepaliveEnabled(),
    ).wait;
    if (!mounted) return;
    setState(() {
      _notifStatus = results.$1;
      _batteryGuide = results.$2;
      _enhancedKeepalive = results.$3;
    });
  }

  Future<void> _toggleRole(CharacterCardDto card, bool nextEnabled) async {
    if (_busyCardIds.contains(card.id)) return;
    setState(() => _busyCardIds.add(card.id));
    try {
      final updated = await LunaRustBridge.setRoleProactiveEnabled(
        card.id,
        nextEnabled,
      );
      await LunaBackgroundBridge.syncProactiveSchedule(
        cardId: card.id,
        enabled: updated.enabled,
        nextWakeEpochMs: updated.nextWakeAtMs,
      );
      if (!mounted) return;
      if (nextEnabled) {
        if (!LunaRustBridge.isLiveProviderReadyFor(card.id)) {
          showLunaToast(context, '已开启，请先为该角色配置文本模型');
        } else if (!_notifStatus.granted) {
          if (_notifStatus.canRequest) {
            final granted =
                await LunaBackgroundBridge.requestNotificationPermission();
            await _refreshSystemStatuses();
            if (mounted && !granted) {
              showLunaToast(context, '已开启，记得授予通知权限哦');
            }
          } else {
            showLunaToast(context, '已开启，记得前往开启通知权限');
          }
        }
      }
    } catch (_) {
      if (mounted) showLunaToast(context, '设置未保存，请重试', isError: true);
    } finally {
      if (mounted) setState(() => _busyCardIds.remove(card.id));
    }
  }

  Future<void> _handleNotificationTap() async {
    HapticFeedback.selectionClick();
    if (_notifStatus.granted) {
      showLunaToast(context, '通知权限已开启');
      return;
    }
    final granted = await LunaBackgroundBridge.requestNotificationPermission();
    await _refreshSystemStatuses();
    if (!mounted) return;
    if (granted) {
      showLunaToast(context, '通知权限已开启');
    } else {
      showLunaToast(context, '请在系统设置中允许通知', isError: true);
    }
  }

  void _toggleBatteryGuide() {
    HapticFeedback.selectionClick();
    final next = !_batteryExpanded;
    setState(() => _batteryExpanded = next);
    LunaGlassMotion.settle(
      _batteryChevron,
      next ? 1.0 : 0.0,
      reverse: !next,
      disableAnimations: MediaQuery.disableAnimationsOf(context),
    );
  }

  Future<void> _requestBatteryWhitelist() async {
    HapticFeedback.selectionClick();
    await LunaBackgroundBridge.requestIgnoreBatteryOptimizations();
    await _refreshSystemStatuses();
  }

  Future<void> _openRomBatterySettings() async {
    HapticFeedback.selectionClick();
    final opened = await LunaBackgroundBridge.openRomBatterySettings();
    if (!opened && mounted) {
      showLunaToast(context, '请手动前往系统设置允许后台运行', isError: true);
    }
  }

  Future<void> _toggleKeepalive(bool next) async {
    if (_togglingKeepalive) return;
    setState(() {
      _togglingKeepalive = true;
      _enhancedKeepalive = next;
    });
    try {
      final actual = await LunaBackgroundBridge.setEnhancedKeepaliveEnabled(
        next,
      );
      if (mounted) setState(() => _enhancedKeepalive = actual);
    } catch (_) {
      if (mounted) {
        setState(() => _enhancedKeepalive = !next);
        showLunaToast(context, '切换增强保活失败', isError: true);
      }
    } finally {
      if (mounted) setState(() => _togglingKeepalive = false);
    }
  }

  String _romGuideCopy(LunaBatteryOptimizationGuideInfo guide) {
    switch (guide.romFamily.toLowerCase()) {
      case 'xiaomi':
      case 'miui':
      case 'hyperos':
        return '在「应用设置 → 省电策略」中设为无限制，并开启「自启动」以防后台被冻结。';
      case 'huawei':
      case 'honor':
      case 'emui':
      case 'magicos':
        return '在「应用启动管理」中关闭自动管理，手动开启「允许自启动」与「允许后台活动」。';
      case 'oppo':
      case 'realme':
      case 'oneplus':
      case 'coloros':
        return '在「耗电管理」中开启「允许完全后台行为」，并在权限隐私中开启「自启动」。';
      case 'vivo':
      case 'iqoo':
      case 'originos':
      case 'funtouch':
        return '在「电池 → 后台耗电管理」中设为「允许后台高耗电」，并开启「自启动」。';
      case 'samsung':
      case 'oneui':
        return '在「电池 → 后台使用限制」中将 Luna 设为「不受限制」，避免深度休眠。';
      default:
        return '将 Luna 加入系统电池优化白名单，可减少后台定时唤醒被系统延迟。';
    }
  }

  String _roleSubtitle(CharacterCardDto card, LunaProactiveRoleConfig config) {
    if (!config.enabled) return '默认关闭';
    if (!LunaRustBridge.isLiveProviderReadyFor(card.id)) {
      return '已开启 · 请先配置文本模型';
    }
    if (config.pausedForUnread) return '已开启 · 等待你回复后继续';
    return '已开启 · 依作息自然主动问候';
  }

  @override
  Widget build(BuildContext context) {
    return LunaSettingsPage(
      screenKey: ProactiveSettingsScreen.screenKey,
      controller: _scrollController,
      adaptiveGlass: true,
      header: LunaGlassPageHeader(
        title: 'AI主动发消息',
        backButtonKey: ProactiveSettingsScreen.backButtonKey,
        backRimAngleRad: -0.28,
        onBack: () => Navigator.of(context).maybePop(),
      ),
      buildChildren: (BuildContext context) {
        final Color pageInk = LunaBackdropStyle.pageForegroundOf(context);
        final Color glassInk = LunaBackdropStyle.glassForegroundOf(context);
        final bool isLight =
            LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light;

        return <Widget>[
          Padding(
            padding: const EdgeInsets.fromLTRB(12.0, 0.0, 12.0, 8.0),
            child: Text(
              '角色开关',
              style: TextStyle(
                color: pageInk.withValues(alpha: 0.62),
                fontSize: 13.0,
                fontWeight: FontWeight.w600,
                letterSpacing: 0.4,
              ),
            ),
          ),
          ValueListenableBuilder<PersonaLibraryDto>(
            valueListenable: LunaRustBridge.personaLibrary,
            builder: (BuildContext context, PersonaLibraryDto library, _) {
              return ValueListenableBuilder<List<LunaProactiveRoleConfig>>(
                valueListenable: LunaRustBridge.proactiveConfigs,
                builder:
                    (
                      BuildContext context,
                      List<LunaProactiveRoleConfig> configs,
                      _,
                    ) {
                      final byId = <String, LunaProactiveRoleConfig>{
                        for (final c in configs) c.cardId: c,
                      };
                      return LiquidGlassCard(
                        borderRadius: 26.0,
                        rimIntensity: 0.60,
                        frostStrength: 0.40,
                        rimAngleRad: -0.32,
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: <Widget>[
                            for (int i = 0; i < library.cards.length; i++) ...[
                              if (i > 0) const LunaGlassCardDivider(),
                              Builder(
                                builder: (BuildContext context) {
                                  final card = library.cards[i];
                                  final cfg =
                                      byId[card.id] ??
                                      LunaProactiveRoleConfig(
                                        cardId: card.id,
                                        enabled: false,
                                      );
                                  final name = LunaRustBridge.displayNameFor(
                                    card.id,
                                  );
                                  return _RoleProactiveRow(
                                    card: card,
                                    displayName: name,
                                    subtitle: _roleSubtitle(card, cfg),
                                    enabled: cfg.enabled,
                                    busy: _busyCardIds.contains(card.id),
                                    onChanged: (next) =>
                                        _toggleRole(card, next),
                                  );
                                },
                              ),
                            ],
                          ],
                        ),
                      );
                    },
              );
            },
          ),
          const SizedBox(height: 18.0),
          Padding(
            padding: const EdgeInsets.fromLTRB(12.0, 0.0, 12.0, 8.0),
            child: Text(
              '通知与后台',
              style: TextStyle(
                color: pageInk.withValues(alpha: 0.62),
                fontSize: 13.0,
                fontWeight: FontWeight.w600,
                letterSpacing: 0.4,
              ),
            ),
          ),
          LiquidGlassCard(
            borderRadius: 26.0,
            rimIntensity: 0.58,
            frostStrength: 0.40,
            rimAngleRad: 0.48,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                LunaSettingsRow(
                  rowKey: ProactiveSettingsScreen.notificationRowKey,
                  icon: (color) => LunaGlyph.bell(size: 20.0, color: color),
                  title: '通知权限',
                  trailingText: _notifStatus.granted ? '已开启' : '去开启',
                  highlightValue: !_notifStatus.granted,
                  showChevron: !_notifStatus.granted,
                  onTap: _handleNotificationTap,
                ),
                const LunaGlassCardDivider(),
                LunaSettingsRow(
                  rowKey: ProactiveSettingsScreen.batteryRowKey,
                  icon: (color) => LunaGlyph.battery(size: 20.0, color: color),
                  title: '省电与后台白名单',
                  trailingText: _batteryGuide.isIgnoringBattery ? '已加入' : '去设置',
                  highlightValue: !_batteryGuide.isIgnoringBattery,
                  chevronProgress: _batteryChevron,
                  onTap: _toggleBatteryGuide,
                ),
                LunaGlassReveal(
                  child: _batteryExpanded
                      ? Padding(
                          key: ProactiveSettingsScreen.batteryGuideKey,
                          padding: const EdgeInsets.fromLTRB(
                            18.0,
                            2.0,
                            18.0,
                            16.0,
                          ),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: <Widget>[
                              Text(
                                '${_batteryGuide.displayRomLabel} 后台保活建议',
                                style: TextStyle(
                                  color: glassInk,
                                  fontSize: 13.0,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                              const SizedBox(height: 6.0),
                              Text(
                                _romGuideCopy(_batteryGuide),
                                style: TextStyle(
                                  color: glassInk.withValues(alpha: 0.72),
                                  fontSize: 12.6,
                                  height: 1.45,
                                ),
                              ),
                              const SizedBox(height: 12.0),
                              Wrap(
                                spacing: 8.0,
                                runSpacing: 8.0,
                                children: <Widget>[
                                  if (!_batteryGuide.isIgnoringBattery)
                                    _ActionPill(
                                      label: '申请白名单',
                                      foreground: glassInk,
                                      isLight: isLight,
                                      onTap: _requestBatteryWhitelist,
                                    ),
                                  _ActionPill(
                                    label: '前往系统设置',
                                    foreground: glassInk,
                                    isLight: isLight,
                                    onTap: _openRomBatterySettings,
                                  ),
                                ],
                              ),
                            ],
                          ),
                        )
                      : null,
                ),
                const LunaGlassCardDivider(),
                Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 18.0,
                    vertical: 14.0,
                  ),
                  child: Row(
                    children: <Widget>[
                      SizedBox(
                        width: 22.0,
                        child: Center(
                          child: LunaGlyph.pulseBolt(
                            size: 20.0,
                            color: glassInk,
                          ),
                        ),
                      ),
                      const SizedBox(width: 12.0),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            Text(
                              '增强保活模式',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                color: glassInk,
                                fontSize: 15.5,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                            const SizedBox(height: 2.0),
                            Text(
                              '默认关闭 · 减少国产系统清理后台唤醒',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                color: glassInk.withAlpha(0x9E),
                                fontSize: 12.5,
                              ),
                            ),
                          ],
                        ),
                      ),
                      const SizedBox(width: 12.0),
                      LunaGlassSwitch(
                        key: ProactiveSettingsScreen.keepaliveSwitchKey,
                        value: _enhancedKeepalive,
                        enabled: !_togglingKeepalive,
                        semanticsLabel: '增强保活模式',
                        onChanged: _toggleKeepalive,
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ];
      },
    );
  }
}

class _RoleProactiveRow extends StatelessWidget {
  const _RoleProactiveRow({
    required this.card,
    required this.displayName,
    required this.subtitle,
    required this.enabled,
    required this.busy,
    required this.onChanged,
  });

  final CharacterCardDto card;
  final String displayName;
  final String subtitle;
  final bool enabled;
  final bool busy;
  final ValueChanged<bool> onChanged;

  @override
  Widget build(BuildContext context) {
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 18.0, vertical: 13.0),
      child: Row(
        children: <Widget>[
          LunaCharacterAvatar(
            cardId: card.id,
            displayName: displayName,
            avatarPath: card.avatarPath,
            size: 36.0,
          ),
          const SizedBox(width: 12.0),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(
                  displayName,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: foreground,
                    fontSize: 15.5,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: 2.0),
                Text(
                  subtitle,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: foreground.withAlpha(0x9E),
                    fontSize: 12.5,
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(width: 12.0),
          LunaGlassSwitch(
            key: ProactiveSettingsScreen.roleSwitchKey(card.id),
            value: enabled,
            enabled: !busy,
            semanticsLabel: '$displayName 主动发消息',
            onChanged: onChanged,
          ),
        ],
      ),
    );
  }
}

class _ActionPill extends StatelessWidget {
  const _ActionPill({
    required this.label,
    required this.foreground,
    required this.isLight,
    required this.onTap,
  });

  final String label;
  final Color foreground;
  final bool isLight;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return LunaElasticPress(
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: onTap,
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 14.0, vertical: 8.0),
          decoration: ShapeDecoration(
            color: foreground.withValues(alpha: isLight ? 0.10 : 0.14),
            shape: const StadiumBorder(),
          ),
          child: Text(
            label,
            style: TextStyle(
              color: foreground,
              fontSize: 13.0,
              fontWeight: FontWeight.w600,
            ),
          ),
        ),
      ),
    );
  }
}
