import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/luna_home_page.dart';
import 'package:luna/screens/character_memory_screen.dart';
import 'package:luna/screens/customize_screen.dart';
import 'package:luna/screens/luna_diagnostics_screen.dart';
import 'package:luna/screens/moments_screen.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/screens/proactive_settings_screen.dart';
import 'package:luna/screens/role_settings_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/moments.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_prism_localizations.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_glass_text_editor.dart';
import 'package:luna/widgets/luna_surface.dart';

Widget _wrap(Widget child) {
  final resolved = LunaThemeResolver.resolve(
    LunaRustBridge.appearanceConfig.value,
    platformBrightness: Brightness.light,
  );
  return MaterialApp(
    localizationsDelegates: lunaLocalizationsDelegates,
    supportedLocales: const <Locale>[Locale('zh'), Locale('en')],
    theme: resolved.materialTheme,
    builder: (context, inner) =>
        LunaPrismHost(resolved: resolved, child: inner ?? const SizedBox()),
    home: child,
  );
}

class _MomentsApi extends RustLibApi {
  Completer<List<MomentDto>>? firstPage;
  bool liked = false;
  final requests = <int?>[];
  @override
  Future<List<MomentDto>> crateApiMomentsMomentsBefore({int? before}) async {
    requests.add(before);
    if (firstPage case final pending?) return pending.future;
    return [
      for (var id in [8, 5])
        if (before == null || id < before)
          MomentDto(
            id: id,
            author: '',
            body: '动态$id',
            hasPhoto: false,
            createdMs: 1000,
            liked: liked && id == 5,
            comments: const [],
          ),
    ];
  }

  @override
  Future<void> crateApiMomentsChangeMoment({
    required int id,
    required bool delete,
  }) async {
    expect(id, 5);
    expect(delete, isFalse);
    liked = !liked;
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  setUp(() {
    LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
      surfaceStyle: 'standard',
      chatBgImagePath: '',
      settingsBgImagePath: '',
    );
  });

  testWidgets('Moments waits for a confirmed empty first page', (tester) async {
    final page = Completer<List<MomentDto>>();
    final api = _MomentsApi()..firstPage = page;
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
    await tester.pumpWidget(_wrap(const MomentsScreen()));
    await tester.pump(const Duration(milliseconds: 100));
    expect(find.text('分享第一条动态'), findsNothing);
    page.complete([]);
    await tester.pumpAndSettle();
    expect(find.text('分享第一条动态'), findsOneWidget);
  });

  testWidgets('Moments retains its timeline throughout tab transitions', (
    tester,
  ) async {
    final api = _MomentsApi();
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
    await tester.pumpWidget(_wrap(const LunaHomePage()));
    await tester.pumpAndSettle();
    final feed = find.byType(MomentsScreen, skipOffstage: false);
    final state = tester.state(feed);
    for (final key in [
      LunaHomePage.tabMomentsKey,
      LunaHomePage.tabLunaKey,
      LunaHomePage.tabMomentsKey,
      LunaHomePage.tabMeKey,
      LunaHomePage.tabMomentsKey,
    ]) {
      await tester.tap(find.byKey(key));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 50));
      expect(tester.state(feed), same(state));
      expect(find.text('分享第一条动态'), findsNothing);
      await tester.pumpAndSettle();
      expect(tester.state(feed), same(state));
      if (key == LunaHomePage.tabMomentsKey) {
        expect(find.text('动态8'), findsOneWidget);
      }
    }
    expect(api.requests, [null]);
  });

  testWidgets('Like reloads only the touched portion of the local timeline', (
    tester,
  ) async {
    final api = _MomentsApi();
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
    await tester.pumpWidget(_wrap(const MomentsScreen()));
    await tester.pumpAndSettle();
    expect(find.text('动态8'), findsOneWidget);
    await tester.tap(find.byTooltip('喜欢').last);
    await tester.pumpAndSettle();
    expect(api.requests, [null, 6]);
    expect(find.byTooltip('取消喜欢'), findsOneWidget);
    expect(find.text('动态8'), findsOneWidget);
  });

  testWidgets(
    'U4 secondary screens render zero LiquidGlassBackdrop in standard Material You mode',
    (WidgetTester tester) async {
      final screens = <Widget>[
        const MomentsScreen(),
        const RoleSettingsScreen(cardId: 'default_luna'),
        const PersonaCollectionScreen(),
        const MemoryCollectionScreen(),
        const PersonaScreen(isCreating: true),
        const CustomizeScreen(cardId: 'default_luna'),
        const TextModelConfigScreen(cardId: 'default_luna'),
        const ProactiveSettingsScreen(),
        const LunaDiagnosticsScreen(),
      ];

      for (final screen in screens) {
        await tester.pumpWidget(_wrap(screen));
        await tester.pumpAndSettle();
        expect(
          find.byType(LiquidGlassBackdrop),
          findsNothing,
          reason:
              '${screen.runtimeType} should use zero shader in standard mode',
        );
      }
    },
  );

  testWidgets(
    'U4 dialogs use LunaSurface + prism.PressSurface in standard mode and preserve liquid_glass',
    (WidgetTester tester) async {
      bool? destructiveResult;
      String? editedText;

      await tester.pumpWidget(
        _wrap(
          Scaffold(
            body: Builder(
              builder: (context) => Column(
                children: [
                  TextButton(
                    onPressed: () async {
                      destructiveResult = await showLunaDestructiveConfirmation(
                        context,
                        title: '删除测试？',
                        message: '测试提示',
                        confirmLabel: '确认删除',
                      );
                    },
                    child: const Text('open_destructive'),
                  ),
                  TextButton(
                    onPressed: () async {
                      editedText = await showLunaGlassTextEditor(
                        context,
                        title: '编辑名称',
                        initialText: 'Luna',
                        limit: 20,
                      );
                    },
                    child: const Text('open_editor'),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.text('open_destructive'));
      await tester.pumpAndSettle();
      expect(find.byType(LiquidGlassBackdrop), findsNothing);
      expect(find.byType(LunaSurface), findsOneWidget);
      await tester.tap(find.widgetWithText(prism.PressSurface, '确认删除'));
      await tester.pumpAndSettle();
      expect(destructiveResult, isTrue);

      await tester.tap(find.text('open_editor'));
      await tester.pumpAndSettle();
      expect(find.byType(LiquidGlassBackdrop), findsNothing);
      expect(find.byType(LunaSurface), findsOneWidget);
      await tester.enterText(find.byType(TextField), 'Luna U4');
      await tester.tap(find.widgetWithText(prism.PressSurface, '保存'));
      await tester.pumpAndSettle();
      expect(editedText, 'Luna U4');
    },
  );

  testWidgets(
    'MemoryCollectionScreen popping back from CharacterMemoryScreen triggers no async setState error',
    (WidgetTester tester) async {
      await tester.pumpWidget(_wrap(const MemoryCollectionScreen()));
      await tester.pumpAndSettle();

      await tester.tap(find.text('Luna'));
      await tester.pumpAndSettle();
      expect(find.byKey(CharacterMemoryScreen.screenKey), findsOneWidget);

      await tester.tap(find.byKey(CharacterMemoryScreen.backButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('luna_memory_collection')), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );
}
