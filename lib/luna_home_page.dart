import 'dart:async';

import 'package:flutter/material.dart';
import 'package:luna/screens/luna_chat_list_screen.dart';
import 'package:luna/screens/moments_screen.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/services/luna_background_bridge.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_floating_navigation_dock.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_wallpaper_availability.dart';

import 'luna_chat_engine.dart';
import 'luna_chat_screen.dart';

/// Root 3-tab shell hosting:
/// - Tab 0 (`Luna`): WeChat-style character message list
/// - Tab 1 (`朋友圈`): Reserved moments screen
/// - Tab 2 (`我`): Global settings & management hub
/// Floating above all tabs is [LunaFloatingNavigationDock].
class LunaHomePage extends StatefulWidget {
  const LunaHomePage({super.key, this.chatCompletion, this.onResume});

  @visibleForTesting
  final LunaChatCompletion? chatCompletion;
  final VoidCallback? onResume;

  static const Key tabLunaKey = Key('luna_tab_luna');
  static const Key tabMomentsKey = Key('luna_tab_moments');
  static const Key tabMeKey = Key('luna_tab_me');

  @override
  State<LunaHomePage> createState() => _LunaHomePageState();
}

class _LunaHomePageState extends State<LunaHomePage>
    with TickerProviderStateMixin, WidgetsBindingObserver {
  static const int _tabCount = 3;
  static const Duration _tabFadeInDuration = Duration(milliseconds: 260);
  static const Duration _tabFadeOutDuration = Duration(milliseconds: 210);

  late final LunaChatEngine _engine;
  late final List<AnimationController> _tabOpacities;
  int _selectedTab = 0;
  bool _creatingRole = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _engine = LunaChatEngine(
      chatCompletion: widget.chatCompletion,
      onToast: (message, {bool isError = false}) {
        if (mounted) showLunaToast(context, message, isError: isError);
      },
    );
    LunaBackgroundBridge.ensureHandlerRegistered();
    LunaBackgroundBridge.onNotificationDeepLink = _handleNotificationDeepLink;
    LunaBackgroundBridge.onDetachedJobUpdated =
        _engine.handleNativeDetachedJobUpdated;
    unawaited(_consumeInitialDeepLink());
    _tabOpacities = List<AnimationController>.generate(
      _tabCount,
      (int i) => AnimationController(
        vsync: this,
        value: i == _selectedTab ? 1.0 : 0.0,
        duration: _tabFadeInDuration,
        reverseDuration: _tabFadeOutDuration,
      ),
      growable: false,
    );
  }

  @override
  void dispose() {
    if (identical(
      LunaBackgroundBridge.onNotificationDeepLink,
      _handleNotificationDeepLink,
    )) {
      LunaBackgroundBridge.onNotificationDeepLink = null;
    }
    if (identical(
      LunaBackgroundBridge.onDetachedJobUpdated,
      _engine.handleNativeDetachedJobUpdated,
    )) {
      LunaBackgroundBridge.onDetachedJobUpdated = null;
    }
    WidgetsBinding.instance.removeObserver(this);
    for (final AnimationController controller in _tabOpacities) {
      controller.dispose();
    }
    _engine.dispose();
    super.dispose();
  }

  Future<void> _consumeInitialDeepLink() async {
    final String? cardId = await LunaBackgroundBridge.consumeInitialDeepLink();
    if (!mounted || cardId == null) return;
    await _handleNotificationDeepLink(cardId);
  }

  Future<void> _handleNotificationDeepLink(String cardId) async {
    await _engine.waitForHistoryReady();
    if (!mounted) return;
    if (LunaRustBridge.characterCard(cardId) == null) {
      await LunaRustBridge.ensureInitialized();
      if (!mounted || LunaRustBridge.characterCard(cardId) == null) return;
    }
    await _engine.syncBackgroundInbox();
    if (!mounted) return;
    unawaited(LunaBackgroundBridge.clearRoleNotification(cardId));
    if (_engine.openCardId == cardId) {
      unawaited(LunaBackgroundBridge.setActiveForegroundRole(cardId));
      return;
    }
    if (_selectedTab != 0) {
      _selectTab(0);
    }
    final NavigatorState? nav = Navigator.maybeOf(context);
    if (nav != null && nav.canPop()) {
      nav.popUntil((Route<dynamic> route) => route.isFirst);
    }
    if (mounted) {
      _openRoleChat(cardId);
    }
  }

  @override
  void didHaveMemoryPressure() {
    _engine.handleMemoryPressure();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    _engine.handleLifecycleState(state);
    if (state == AppLifecycleState.resumed) widget.onResume?.call();
  }

  void _selectTab(int nextIndex) {
    if (nextIndex == _selectedTab || nextIndex < 0 || nextIndex >= _tabCount) {
      return;
    }
    FocusManager.instance.primaryFocus?.unfocus();
    final bool disable = MediaQuery.disableAnimationsOf(context);
    setState(() => _selectedTab = nextIndex);
    for (int i = 0; i < _tabCount; i++) {
      final AnimationController ctrl = _tabOpacities[i];
      if (disable) {
        ctrl.value = i == nextIndex ? 1.0 : 0.0;
      } else if (i == nextIndex) {
        ctrl.animateTo(1.0, curve: Curves.easeOutCubic);
      } else {
        ctrl.animateTo(0.0, curve: Curves.easeInOutCubic);
      }
    }
  }

  void _openRoleChat(String cardId) {
    FocusManager.instance.primaryFocus?.unfocus();
    unawaited(_engine.enterRoleChat(cardId));
    Navigator.of(context).push<void>(
      LunaGlassPageRoute<void>(
        builder: (_) => LunaChatScreen(cardId: cardId, engine: _engine),
      ),
    );
  }

  Future<void> _createRole() async {
    if (_creatingRole) return;
    setState(() => _creatingRole = true);
    try {
      final bool? created = await Navigator.of(context).push<bool>(
        LunaGlassPageRoute<bool>(
          builder: (_) => const PersonaScreen(isCreating: true),
        ),
      );
      if (created == true && mounted) {
        showLunaToast(context, '已添加角色', anchor: LunaToastAnchor.floating);
      }
    } catch (_) {
      if (mounted) showLunaToast(context, '无法添加角色', isError: true);
    } finally {
      if (mounted) setState(() => _creatingRole = false);
    }
  }

  Future<void> _deleteRole(String cardId) async {
    try {
      await _engine.deleteRoleChat(cardId);
      await LunaRustBridge.deleteCharacterCardEntry(cardId);
      if (mounted) {
        showLunaToast(
          context,
          '已删除角色',
          isDestructive: true,
          anchor: LunaToastAnchor.floating,
        );
      }
    } catch (_) {
      if (mounted) {
        showLunaToast(
          context,
          '删除角色失败',
          isError: true,
          anchor: LunaToastAnchor.floating,
        );
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final List<LunaDockDestination> destinations = <LunaDockDestination>[
      LunaDockDestination(
        key: LunaHomePage.tabLunaKey,
        label: 'Luna',
        icon: (color, selected) =>
            LunaGlyph.chatTab(size: 22.5, color: color, filled: selected),
      ),
      LunaDockDestination(
        key: LunaHomePage.tabMomentsKey,
        label: '朋友圈',
        icon: (color, selected) =>
            LunaGlyph.momentsTab(size: 22.5, color: color, filled: selected),
      ),
      LunaDockDestination(
        key: LunaHomePage.tabMeKey,
        label: '我',
        icon: (color, selected) =>
            LunaGlyph.meTab(size: 22.5, color: color, filled: selected),
      ),
    ];

    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (context, appearance, _) {
        final Color homeBackdropColor = Color(appearance.settingsBgColor);

        final List<Widget> tabPages = <Widget>[
          ListenableBuilder(
            listenable: _engine,
            builder: (context, _) => LunaChatListScreen(
              conversations: _engine.conversations,
              messagesByConversation: _engine.messagesByConversation,
              draftPreviewFor: _engine.draftPreviewForCard,
              isTypingFor: _engine.isTypingForCard,
              lastDeliveredReply: _engine.lastDeliveredReply,
              onOpenRole: _openRoleChat,
              onCreateRole: _createRole,
              onTogglePinRole: _engine.togglePinRole,
              onClearRoleChat: (cardId) async {
                await _engine.clearRoleChat(cardId);
                if (context.mounted) {
                  showLunaToast(
                    context,
                    '已清空聊天记录',
                    anchor: LunaToastAnchor.floating,
                  );
                }
              },
              onDeleteRole: _deleteRole,
            ),
          ),
          const MomentsScreen(),
          const SettingsScreen(embeddedInTab: true),
        ];

        return Scaffold(
          backgroundColor: homeBackdropColor,
          resizeToAvoidBottomInset: false,
          body: Stack(
            fit: StackFit.expand,
            children: <Widget>[
              Positioned.fill(
                child: AnimatedContainer(
                  duration: const Duration(milliseconds: 240),
                  curve: Curves.easeOutCubic,
                  color: homeBackdropColor,
                ),
              ),
              for (int i = 0; i < _tabCount; i++)
                _LunaCrossFadeTabSlot(
                  key: ValueKey<int>(i),
                  active: i == _selectedTab,
                  animation: _tabOpacities[i],
                  child: tabPages[i],
                ),
              Positioned(
                left: 0.0,
                right: 0.0,
                bottom: 0.0,
                child: LunaWallpaperAvailability(
                  path: appearance.settingsBgImagePath,
                  builder: (_, existingPath) => LunaBackdropStyle(
                    solidColor: existingPath == null ? homeBackdropColor : null,
                    child: LunaFloatingNavigationDock(
                      destinations: destinations,
                      selectedIndex: _selectedTab,
                      accentColor: Color(appearance.accentColor),
                      onSelected: _selectTab,
                    ),
                  ),
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}

/// Persistent tab viewport slot that smoothly cross-fades (opacity + gentle
/// depth scale) between tabs while keeping each tab's state & scroll offset
/// alive and taking zero hit-test or ticker cost once fully hidden.
class _LunaCrossFadeTabSlot extends StatelessWidget {
  const _LunaCrossFadeTabSlot({
    super.key,
    required this.active,
    required this.animation,
    required this.child,
  });

  final bool active;
  final Animation<double> animation;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: animation,
      child: RepaintBoundary(child: child),
      builder: (context, cachedChild) {
        final double v = animation.value.clamp(0.0, 1.0);
        final bool hidden = !active && v <= 0.004;
        return Offstage(
          offstage: hidden,
          child: TickerMode(
            enabled: !hidden,
            child: IgnorePointer(
              ignoring: !active,
              child: ExcludeSemantics(
                excluding: !active,
                child: Opacity(opacity: v, child: cachedChild),
              ),
            ),
          ),
        );
      },
    );
  }
}

/// Dedicated single-role continuous chat screen pushed via [LunaGlassPageRoute].
/// Top bar: back button (`←`), Liquid Glass character name/typing pill, and
/// role settings gear (`⚙`). Zero sidebar drawer or "new chat" concept.
