import 'dart:async';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:luna/screens/startup_agreement.dart';
import 'package:luna/screens/voice_call_screen.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_monet.dart';
import 'package:luna/theme/luna_prism_localizations.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_update_island.dart';

import 'luna_chat_engine.dart';
import 'luna_home_page.dart';

final _appNavigator = GlobalKey<NavigatorState>();
Timer? _pendingUpdateCheck;

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  configureLunaSystemUi();
  runApp(
    const LunaApp(
      onEnter: _scheduleLunaUpdateCheck,
      onResume: _scheduleLunaUpdateCheck,
    ),
  );
  WidgetsBinding.instance.addPostFrameCallback((_) {
    if (kDebugMode) {
      debugPrint(
        '[Luna] Impeller ImageFilter.shader supported: '
        '${ui.ImageFilter.isShaderFilterSupported}',
      );
    }
    runLunaDetached(
      LunaMonetService.refreshSystemAccent(),
      LunaEvent.engineFailed,
    );
    runLunaDetached(_initEngineAndTheme(), LunaEvent.engineFailed);
    Timer(const Duration(seconds: 1), () {
      LunaDiagnostics.record(LunaEvent.launch);
      runLunaDetached(LunaDiagnostics.initialize(), LunaEvent.storageFailed);
    });
  });
}

Future<void> _initEngineAndTheme() async {
  await LunaRustBridge.ensureInitialized();
  final AppearanceConfigDto cfg = LunaRustBridge.appearanceConfig.value;
  if (cfg.parsedSurfaceStyle == LunaSurfaceStyle.liquidGlass) {
    unawaited(LiquidGlassShaderCache.preloadAll());
  }
  await _backfillWallpaperSeeds(cfg);
}

Future<void> _backfillWallpaperSeeds(AppearanceConfigDto cfg) async {
  int nextHomeSeed = cfg.homeWallpaperSeed;
  int nextChatSeed = cfg.chatWallpaperSeed;
  bool changed = false;
  if (cfg.settingsBgImagePath.isNotEmpty && nextHomeSeed == 0) {
    nextHomeSeed = await LunaMonetService.extractWallpaperSeed(
      cfg.settingsBgImagePath,
    );
    changed = nextHomeSeed != 0;
  }
  if (cfg.chatBgImagePath.isNotEmpty && nextChatSeed == 0) {
    nextChatSeed = await LunaMonetService.extractWallpaperSeed(
      cfg.chatBgImagePath,
    );
    changed = changed || nextChatSeed != 0;
  }
  if (changed) {
    final AppearanceConfigDto latest = LunaRustBridge.appearanceConfig.value;
    if (latest.settingsBgImagePath == cfg.settingsBgImagePath &&
        latest.chatBgImagePath == cfg.chatBgImagePath) {
      await LunaRustBridge.updateAppearance(
        latest.copyWith(
          homeWallpaperSeed: nextHomeSeed != 0 ? nextHomeSeed : null,
          chatWallpaperSeed: nextChatSeed != 0 ? nextChatSeed : null,
        ),
      );
    }
  }
  final roleEntries = LunaRustBridge.roleChatBackgrounds.value.entries.toList(
    growable: false,
  );
  for (final entry in roleEntries) {
    final bg = entry.value;
    if (bg.chatBgImagePath.isEmpty || bg.chatWallpaperSeed != 0) continue;
    final seed = await LunaMonetService.extractWallpaperSeed(
      bg.chatBgImagePath,
    );
    if (seed == 0) continue;
    final latest = LunaRustBridge.roleChatBackgroundFor(entry.key);
    if (latest == null || latest.chatBgImagePath != bg.chatBgImagePath) {
      continue;
    }
    await LunaRustBridge.updateRoleChatBackground(
      entry.key,
      RoleChatBackgroundDto(
        chatBgColor: 0,
        chatBgImagePath: bg.chatBgImagePath,
        chatWallpaperSeed: seed,
      ),
    );
  }
}

void _scheduleLunaUpdateCheck() {
  _pendingUpdateCheck?.cancel();
  _pendingUpdateCheck = Timer(const Duration(seconds: 1), () {
    _pendingUpdateCheck = null;
    if (WidgetsBinding.instance.lifecycleState != AppLifecycleState.resumed) {
      return;
    }
    final context = _appNavigator.currentState?.overlay?.context;
    if (context != null) {
      runLunaDetached(
        checkAndShowLunaUpdate(context, manual: false),
        LunaEvent.updateCheckFailed,
      );
    }
  });
}

class LunaApp extends StatefulWidget {
  const LunaApp({super.key, this.onEnter, this.onResume, this.chatCompletion});

  final VoidCallback? onEnter;
  final VoidCallback? onResume;
  @visibleForTesting
  final LunaChatCompletion? chatCompletion;

  @override
  State<LunaApp> createState() => _LunaAppState();
}

class _LunaAppState extends State<LunaApp> with WidgetsBindingObserver {
  late final Listenable _themeListenable = Listenable.merge(<Listenable>[
    LunaRustBridge.appearanceConfig,
    LunaMonetService.systemAccent,
  ]);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      unawaited(LunaMonetService.refreshSystemAccent());
    }
  }

  @override
  Widget build(BuildContext context) {
    final Brightness platformBrightness = MediaQuery.platformBrightnessOf(
      context,
    );
    return AnimatedBuilder(
      animation: _themeListenable,
      builder: (BuildContext context, _) {
        final AppearanceConfigDto appearance =
            LunaRustBridge.appearanceConfig.value;
        final LunaResolvedTheme resolved = LunaThemeResolver.resolve(
          appearance,
          platformBrightness: platformBrightness,
          systemAccent: LunaMonetService.systemAccent.value,
        );
        return MaterialApp(
          title: 'Luna',
          navigatorKey: _appNavigator,
          debugShowCheckedModeBanner: false,
          theme: resolved.materialTheme,
          darkTheme: resolved.materialTheme,
          themeMode: resolved.themeMode,
          localizationsDelegates: lunaLocalizationsDelegates,
          supportedLocales: const <Locale>[Locale('zh', 'CN'), Locale('en')],
          builder: (BuildContext context, Widget? child) => LunaPrismHost(
            resolved: resolved,
            child: VoiceCallLayer(child: child!),
          ),
          home: LunaStartupAgreement(
            onEnter: widget.onEnter,
            child: LunaRootRouteParallaxHost(
              child: LunaHomePage(
                chatCompletion: widget.chatCompletion,
                onResume: widget.onResume,
              ),
            ),
          ),
        );
      },
    );
  }
}
