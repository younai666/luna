import 'dart:async';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/screens/startup_agreement.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_update_island.dart';

import 'luna_chat_engine.dart';
import 'luna_home_page.dart';

final _appNavigator = GlobalKey<NavigatorState>();
Timer? _pendingUpdateCheck;

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  configureLunaSystemUi();
  // Pre-warm both Impeller optical shaders in parallel with widget tree build.
  runLunaDetached(
    LiquidGlassShaderCache.preloadAll(),
    LunaEvent.backgroundFailed,
  );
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
    runLunaDetached(LunaRustBridge.ensureInitialized(), LunaEvent.engineFailed);
    Timer(const Duration(seconds: 1), () {
      LunaDiagnostics.record(LunaEvent.launch);
      runLunaDetached(LunaDiagnostics.initialize(), LunaEvent.storageFailed);
    });
  });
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

class LunaApp extends StatelessWidget {
  const LunaApp({super.key, this.onEnter, this.onResume, this.chatCompletion});

  final VoidCallback? onEnter;
  final VoidCallback? onResume;
  @visibleForTesting
  final LunaChatCompletion? chatCompletion;

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (BuildContext context, AppearanceConfigDto appearance, _) {
        return MaterialApp(
          title: 'Luna',
          navigatorKey: _appNavigator,
          debugShowCheckedModeBanner: false,
          theme: buildLunaTheme(accentColor: Color(appearance.accentColor)),
          builder: (_, child) => AnnotatedRegion<SystemUiOverlayStyle>(
            value: lunaDarkUiOverlayStyle,
            child: child!,
          ),
          home: LunaStartupAgreement(
            onEnter: onEnter,
            child: LunaRootRouteParallaxHost(
              child: LunaHomePage(
                chatCompletion: chatCompletion,
                onResume: onResume,
              ),
            ),
          ),
        );
      },
    );
  }
}
