import 'dart:async';

import 'package:clock/clock.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_background_bridge.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_choices.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_glass_switch.dart';
import 'package:luna/widgets/luna_group_avatar.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';

/// Settings for 「特殊 → AI主动发消息」.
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
  static Key groupSwitchKey(String groupId) =>
      ValueKey<String>('luna_proactive_group_switch_$groupId');

  @override
  State<ProactiveSettingsScreen> createState() =>
      _ProactiveSettingsScreenState();
}

class _ProactiveSettingsScreenState extends State<ProactiveSettingsScreen>
    with WidgetsBindingObserver {
  final ScrollController _scrollController = ScrollController();

  LunaNotificationPermissionStatus _notifStatus =
      const LunaNotificationPermissionStatus(
        granted: true,
        canRequest: false,
        shouldShowRationale: false,
      );
  bool? _batteryAllowed;
  bool _openingBatterySettings = false;
  int _statusRefreshGeneration = 0;
  bool _enhancedKeepalive = false;
  final Set<String> _busyCardIds = <String>{};
  final _busyGroupIds = <String>{};
  List<GroupDetailsDto> _groups = const [];
  final _groupConfigs = <String, ProactiveGroupConfigDto>{};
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
      _loadGroups(),
    ]);
  }

  Future<void> _loadGroups() async {
    await LunaRustBridge.ensureInitialized();
    if (!mounted || !LunaRustBridge.hasMemoryStorage) return;
    try {
      final (summaries, configs) = await (
        LunaGroupBridge.list(),
        LunaGroupBridge.proactiveConfigs(clock.now()),
      ).wait;
      final details = await Future.wait(
        summaries.map((group) => LunaGroupBridge.details(group.groupId)),
      );
      if (!mounted) return;
      setState(() {
        _groups = details;
        _groupConfigs.addEntries(
          configs.map((config) => MapEntry(config.groupId, config)),
        );
      });
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
    }
  }

  Future<void> _toggleGroup(String id, bool enabled) async {
    if (!_busyGroupIds.add(id)) return;
    setState(() {});
    var saved = false;
    try {
      final config = await LunaGroupBridge.setProactiveEnabled(
        id,
        enabled,
        clock.now(),
      );
      saved = true;
      if (mounted) setState(() => _groupConfigs[id] = config);
      await LunaBackgroundBridge.syncGroupProactiveSchedule(id);
      if (!enabled) await LunaBackgroundBridge.clearGroupNotification(id);
      if (enabled &&
          mounted &&
          !_notifStatus.granted &&
          _notifStatus.canRequest) {
        await LunaBackgroundBridge.requestNotificationPermission();
        await _refreshSystemStatuses();
      }
    } catch (_) {
      if (mounted) {
        showLunaToast(context, saved ? '群聊排期暂未同步' : '设置未保存，请重试', isError: true);
      }
    } finally {
      _busyGroupIds.remove(id);
      if (mounted) setState(() {});
    }
  }

  Future<void> _refreshSystemStatuses() async {
    final generation = ++_statusRefreshGeneration;
    final results = await (
      LunaBackgroundBridge.getNotificationPermissionStatus(),
      LunaBackgroundBridge.isIgnoringBatteryOptimizations(),
      LunaBackgroundBridge.isEnhancedKeepaliveEnabled(),
    ).wait;
    if (!mounted || generation != _statusRefreshGeneration) return;
    setState(() {
      _notifStatus = results.$1;
      _batteryAllowed = results.$2;
      if (!_togglingKeepalive) _enhancedKeepalive = results.$3;
    });
  }

  Future<void> _quiet(LunaProactiveRoleConfig cfg) async {
    final now = clock.now();
    final morning = DateTime(
      now.year,
      now.month,
      now.day + (now.hour < 8 ? 0 : 1),
      8,
    );
    final choice = await showLunaChoices<(int, bool)>(context, [
      if (cfg.quietUntilMs > now.millisecondsSinceEpoch)
        ((0, cfg.quietNights), '取消暂停', (c) => LunaGlyph.refresh(color: c)),
      (
        (
          now.add(const Duration(hours: 1)).millisecondsSinceEpoch,
          cfg.quietNights,
        ),
        '暂停 1 小时',
        (c) => LunaGlyph.proactive(color: c),
      ),
      (
        (morning.millisecondsSinceEpoch, cfg.quietNights),
        now.hour < 8 ? '暂停到早上 8 点' : '暂停到明早 8 点',
        (c) => LunaGlyph.scene(color: c),
      ),
      (
        (cfg.quietUntilMs, !cfg.quietNights),
        cfg.quietNights ? '关闭夜间免打扰' : '夜间免打扰 23:00–08:00',
        (c) => LunaGlyph.bell(color: c),
      ),
    ], title: '主动消息');
    if (choice == null || !mounted) return;
    await _updateRole(
      cfg.cardId,
      () => LunaRustBridge.setRoleQuiet(cfg.cardId, choice.$1, choice.$2),
    );
  }

  Future<void> _updateRole(
    String cardId,
    Future<LunaProactiveRoleConfig> Function() save, {
    bool enabling = false,
  }) async {
    if (_busyCardIds.contains(cardId)) return;
    setState(() => _busyCardIds.add(cardId));
    try {
      final updated = await save();
      await LunaBackgroundBridge.syncProactiveSchedule(
        cardId: cardId,
        enabled: updated.enabled,
        nextWakeEpochMs: updated.nextWakeAtMs,
      );
      if (!mounted) return;
      if (enabling) {
        if (!LunaRustBridge.isLiveProviderReadyFor(cardId)) {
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
      if (mounted) setState(() => _busyCardIds.remove(cardId));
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

  Future<void> _handleBatteryTap() async {
    if (_openingBatterySettings) return;
    HapticFeedback.selectionClick();
    setState(() => _openingBatterySettings = true);
    try {
      final handled =
          await LunaBackgroundBridge.openBatteryPermissionSettings();
      if (!mounted) return;
      if (handled) {
        await _refreshSystemStatuses();
      } else {
        showLunaToast(context, '无法打开系统设置', isError: true);
      }
    } on PlatformException {
      if (mounted) showLunaToast(context, '无法打开系统设置', isError: true);
    } finally {
      if (mounted) setState(() => _openingBatterySettings = false);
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

  String _roleSubtitle(CharacterCardDto card, LunaProactiveRoleConfig config) {
    if (!config.enabled) return '默认关闭';
    if (config.quietUntilMs > clock.now().millisecondsSinceEpoch) {
      final end = DateTime.fromMillisecondsSinceEpoch(config.quietUntilMs);
      return '已暂停至 ${end.hour.toString().padLeft(2, '0')}:${end.minute.toString().padLeft(2, '0')}';
    }
    if (config.quietNights) return '夜间免打扰 23:00–08:00';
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
        final bool isStandard =
            LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
        final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
        final Color pageInk = LunaBackdropStyle.pageForegroundOf(context);
        final Color glassInk = LunaBackdropStyle.glassForegroundOf(context);
        final bool overWallpaper = LunaBackdropStyle.hasWallpaperOf(context);
        final Color sectionHeaderColor = isStandard && !overWallpaper
            ? scheme.onSurfaceVariant
            : pageInk.withValues(alpha: 0.68);
        final Color secondaryGlassInk = isStandard
            ? scheme.onSurfaceVariant
            : glassInk.withAlpha(0x9E);

        return <Widget>[
          Padding(
            padding: const EdgeInsets.fromLTRB(12.0, 0.0, 12.0, 8.0),
            child: Text(
              '角色开关',
              style: TextStyle(
                color: sectionHeaderColor,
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
                      return LunaSurface(
                        borderRadius: prism.AppCorner.xl,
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
                                  final name = card.displayName;
                                  return _RoleProactiveRow(
                                    card: card,
                                    displayName: name,
                                    subtitle: _roleSubtitle(card, cfg),
                                    enabled: cfg.enabled,
                                    busy: _busyCardIds.contains(card.id),
                                    onTap:
                                        cfg.enabled &&
                                            LunaRustBridge.hasMemoryStorage
                                        ? () => _quiet(cfg)
                                        : null,
                                    onChanged: (next) => _updateRole(
                                      card.id,
                                      () =>
                                          LunaRustBridge.setRoleProactiveEnabled(
                                            card.id,
                                            next,
                                          ),
                                      enabling: next,
                                    ),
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
          LunaGlassReveal(
            child: _groups.isEmpty
                ? null
                : Column(
                    children: [
                      const SizedBox(height: 18),
                      Align(
                        alignment: AlignmentDirectional.centerStart,
                        child: Padding(
                          padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
                          child: Text(
                            '群聊',
                            style: TextStyle(
                              color: sectionHeaderColor,
                              fontSize: 13,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ),
                      ),
                      LunaSurface(
                        borderRadius: prism.AppCorner.xl,
                        rimIntensity: .60,
                        frostStrength: .40,
                        rimAngleRad: -.32,
                        child: Column(
                          children: [
                            for (final (index, details) in _groups.indexed) ...[
                              if (index > 0) const LunaGlassCardDivider(),
                              Padding(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 18,
                                  vertical: 13,
                                ),
                                child: Row(
                                  children: [
                                    LunaGroupAvatar(
                                      members: details.members,
                                      size: 36,
                                    ),
                                    const SizedBox(width: 12),
                                    Expanded(
                                      child: Text(
                                        details.group.name,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(
                                          color: glassInk,
                                          fontSize: 15.5,
                                          fontWeight: FontWeight.w600,
                                        ),
                                      ),
                                    ),
                                    const SizedBox(width: 12),
                                    LunaGlassSwitch(
                                      key:
                                          ProactiveSettingsScreen.groupSwitchKey(
                                            details.group.groupId,
                                          ),
                                      value:
                                          _groupConfigs[details.group.groupId]
                                              ?.enabled ==
                                          true,
                                      enabled: !_busyGroupIds.contains(
                                        details.group.groupId,
                                      ),
                                      semanticsLabel:
                                          '${details.group.name} 主动发消息',
                                      onChanged: (next) => _toggleGroup(
                                        details.group.groupId,
                                        next,
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                            ],
                          ],
                        ),
                      ),
                    ],
                  ),
          ),
          const SizedBox(height: 18.0),
          Padding(
            padding: const EdgeInsets.fromLTRB(12.0, 0.0, 12.0, 8.0),
            child: Text(
              '通知与后台',
              style: TextStyle(
                color: sectionHeaderColor,
                fontSize: 13.0,
                fontWeight: FontWeight.w600,
                letterSpacing: 0.4,
              ),
            ),
          ),
          LunaSurface(
            borderRadius: prism.AppCorner.xl,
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
                  title: '后台运行权限',
                  trailingText: switch (_batteryAllowed) {
                    true => '已允许',
                    false => '未允许',
                    null => null,
                  },
                  highlightValue: _batteryAllowed == false,
                  onTap: _openingBatterySettings ? null : _handleBatteryTap,
                ),
                LunaGlassReveal(
                  child: _batteryAllowed == false
                      ? Padding(
                          key: ProactiveSettingsScreen.batteryGuideKey,
                          padding: const EdgeInsets.fromLTRB(52, 0, 18, 14),
                          child: Text(
                            '允许不受电池优化限制，并在系统设置中开启后台运行与自启动，以减少漏收消息。',
                            style: TextStyle(
                              color: secondaryGlassInk,
                              fontSize: 12.6,
                              height: 1.45,
                            ),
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
                              '容易漏收消息时开启，会略微增加耗电',
                              style: TextStyle(
                                color: secondaryGlassInk,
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
    required this.onTap,
    required this.enabled,
    required this.busy,
    required this.onChanged,
  });

  final CharacterCardDto card;
  final String displayName;
  final String subtitle;
  final VoidCallback? onTap;
  final bool enabled;
  final bool busy;
  final ValueChanged<bool> onChanged;

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color subtitleColor = isStandard
        ? scheme.onSurfaceVariant
        : foreground.withAlpha(0x9E);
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
            child: Semantics(
              button: onTap != null,
              label: onTap == null ? null : '主动消息免打扰',
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: busy ? null : onTap,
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
                      style: TextStyle(color: subtitleColor, fontSize: 12.5),
                    ),
                  ],
                ),
              ),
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
