import 'dart:async';
import 'dart:convert' show utf8;
import 'dart:io' show FileSystemException, Platform, pid;
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/luna_chat_list_screen.dart';
import 'package:luna/screens/moments_screen.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/screens/role_settings_screen.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/screens/startup_agreement.dart';
import 'package:luna/services/luna_background_bridge.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_directive_sanitizer.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_typing_rhythm.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/proactive.dart' as rust_proactive;
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_floating_navigation_dock.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_top_status_pill.dart';
import 'package:luna/widgets/luna_update_island.dart';
import 'package:luna/widgets/luna_wallpaper_availability.dart';

part 'luna_background_sync.dart';
part 'luna_chat_dispatch.dart';
part 'luna_chat_engine.dart';
part 'luna_chat_media.dart';
part 'luna_chat_screen.dart';
part 'luna_conversation_maintenance.dart';
part 'luna_home_page.dart';

final _appNavigator = GlobalKey<NavigatorState>();

void _runDetached(Future<dynamic> task, LunaEvent failure) {
  unawaited(
    task.then<void>(
      (_) {},
      onError: (Object error, StackTrace trace) {
        LunaDiagnostics.record(failure);
      },
    ),
  );
}

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  configureLunaSystemUi();
  // Pre-warm both Impeller optical shaders in parallel with widget tree build.
  _runDetached(LiquidGlassShaderCache.preloadAll(), LunaEvent.backgroundFailed);
  runApp(const LunaApp(onEnter: _scheduleLunaUpdateCheck));
  WidgetsBinding.instance.addPostFrameCallback((_) {
    if (kDebugMode) {
      debugPrint(
        '[Luna] Impeller ImageFilter.shader supported: '
        '${ui.ImageFilter.isShaderFilterSupported}',
      );
    }
    _runDetached(LunaRustBridge.ensureInitialized(), LunaEvent.engineFailed);
    Timer(const Duration(seconds: 1), () {
      LunaDiagnostics.record(LunaEvent.launch);
      _runDetached(LunaDiagnostics.initialize(), LunaEvent.storageFailed);
    });
  });
}

void _scheduleLunaUpdateCheck() {
  Timer(const Duration(seconds: 1), () {
    final context = _appNavigator.currentState?.overlay?.context;
    if (context != null) {
      _runDetached(
        checkAndShowLunaUpdate(context, manual: false),
        LunaEvent.updateCheckFailed,
      );
    }
  });
}

class LunaApp extends StatelessWidget {
  const LunaApp({super.key, this.onEnter, this.chatCompletion});

  final VoidCallback? onEnter;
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
              child: LunaHomePage(chatCompletion: chatCompletion),
            ),
          ),
        );
      },
    );
  }
}
