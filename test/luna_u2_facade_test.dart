import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/luna_home_page.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/luna_chat_list_screen.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_user_profile.dart';
import 'package:luna/src/rust/api/app_update.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_monet.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_prism_localizations.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_floating_navigation_dock.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_update_island.dart';

class _U2ProfileAndUpdateApi extends Fake implements RustLibApi {
  _U2ProfileAndUpdateApi({this.nickname = '林知', this.updateResult});

  String nickname;
  final List<String> savedNicknames = <String>[];
  final LunaUpdateCheck? updateResult;

  @override
  Future<String> crateApiGroupChatGetUserNickname() async => nickname;

  @override
  Future<String> crateApiGroupChatGetUserGender() async => '';

  @override
  Future<String> crateApiGroupChatSetUserNickname({
    required String nickname,
  }) async {
    savedNicknames.add(nickname);
    return this.nickname = nickname;
  }

  @override
  Future<LunaUpdateCheck> crateApiAppUpdateCheckLunaUpdate({
    required String installedVersion,
    required List<String> abis,
    required String cacheDir,
    required bool manual,
  }) async => updateResult ?? const LunaUpdateCheck();
}

Future<void> _pumpWithPrismHost(
  WidgetTester tester,
  Widget home, {
  Brightness brightness = Brightness.light,
}) async {
  tester.platformDispatcher.platformBrightnessTestValue = brightness;
  addTearDown(tester.platformDispatcher.clearPlatformBrightnessTestValue);
  await tester.pumpWidget(
    ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (BuildContext context, AppearanceConfigDto config, _) {
        final LunaResolvedTheme resolved = LunaThemeResolver.resolve(
          config,
          platformBrightness: brightness,
          systemAccent: LunaMonetService.systemAccent.value,
        );
        return MaterialApp(
          theme: resolved.materialTheme,
          darkTheme: resolved.materialTheme,
          themeMode: resolved.themeMode,
          localizationsDelegates: lunaLocalizationsDelegates,
          builder: (BuildContext context, Widget? child) =>
              LunaPrismHost(resolved: resolved, child: child!),
          home: home,
        );
      },
    ),
  );
  await tester.pumpAndSettle();
}

void main() {
  testWidgets(
    'Floating navigation dock uses zero shaders in standard mode, keeps LiquidGlassBackdrop in liquid_glass, and drags across tabs',
    (WidgetTester tester) async {
      final original = LunaRustBridge.appearanceConfig.value;
      addTearDown(() => LunaRustBridge.appearanceConfig.value = original);
      LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
        surfaceStyle: 'standard',
      );

      int selected = 0;
      final destinations = <LunaDockDestination>[
        LunaDockDestination(
          key: LunaHomePage.tabLunaKey,
          label: 'Luna',
          icon: (_, _) => const SizedBox.square(dimension: 20),
        ),
        LunaDockDestination(
          key: LunaHomePage.tabMomentsKey,
          label: '朋友圈',
          icon: (_, _) => const SizedBox.square(dimension: 20),
        ),
        LunaDockDestination(
          key: LunaHomePage.tabMeKey,
          label: '我',
          icon: (_, _) => const SizedBox.square(dimension: 20),
        ),
      ];

      await _pumpWithPrismHost(
        tester,
        StatefulBuilder(
          builder: (BuildContext context, StateSetter setState) => Scaffold(
            body: Align(
              alignment: Alignment.bottomCenter,
              child: LunaFloatingNavigationDock(
                destinations: destinations,
                selectedIndex: selected,
                accentColor: LunaThemeScope.of(context).accentColor,
                onSelected: (int next) => setState(() => selected = next),
              ),
            ),
          ),
        ),
      );

      final dockFinder = find.byKey(LunaFloatingNavigationDock.dockKey);
      expect(dockFinder, findsOneWidget);
      expect(
        find.descendant(of: dockFinder, matching: find.byType(LiquidGlassBackdrop)),
        findsNothing,
      );

      // Drag from first destination across to the third destination.
      final Rect dockRect = tester.getRect(dockFinder);
      final TestGesture gesture = await tester.startGesture(
        Offset(dockRect.left + 32.0, dockRect.center.dy),
      );
      await tester.pump(const Duration(milliseconds: 40));
      await gesture.moveTo(Offset(dockRect.right - 32.0, dockRect.center.dy));
      await tester.pump(const Duration(milliseconds: 60));
      await gesture.up();
      await tester.pumpAndSettle();
      expect(selected, 2);

      // Switching to liquid_glass restores LiquidGlassBackdrop.
      LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
        surfaceStyle: 'liquid_glass',
      );
      await tester.pumpAndSettle();
      expect(
        find.descendant(of: dockFinder, matching: find.byType(LiquidGlassBackdrop)),
        findsOneWidget,
      );
    },
  );

  testWidgets(
    'Chat list uses prism_ui tonal pinned styling, PressSurface rows, and morphing PopupMenu for plus & long-press',
    (WidgetTester tester) async {
      final originalConfig = LunaRustBridge.appearanceConfig.value;
      final originalLibrary = LunaRustBridge.personaLibrary.value;
      addTearDown(() {
        LunaRustBridge.appearanceConfig.value = originalConfig;
        LunaRustBridge.personaLibrary.value = originalLibrary;
      });
      LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
        surfaceStyle: 'standard',
      );
      final defaultCard = originalLibrary.cards.first;
      const secondCard = CharacterCardDto(
        id: 'u2_role_b',
        name: '青禾',
        remarkName: '',
        description: '海边咖啡店店员',
        characterSetting: '',
        relationshipBaseline: '',
        openingStatement: '',
        chatStyle: '',
        advancedPrompt: '',
        marks: '',
        avatarPath: '',
        isDefault: false,
        scene: '',
      );
      LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
        activeCardId: defaultCard.id,
        cards: <CharacterCardDto>[defaultCard, secondCard],
      );

      String? toggledPinId;
      String? deletedRoleId;
      await _pumpWithPrismHost(
        tester,
        LunaChatListScreen(
          conversations: <LunaConversationSummary>[
            LunaConversationSummary(
              id: 'chat_pinned',
              title: secondCard.name,
              isPinned: true,
              characterCardId: secondCard.id,
            ),
            LunaConversationSummary(
              id: 'chat_normal',
              title: defaultCard.name,
              isPinned: false,
              characterCardId: defaultCard.id,
            ),
          ],
          conversationPreview: (_) => (message: null, lastAtMs: null),
          draftPreviewFor: (_) => null,
          onOpenRole: (_) {},
          onCreateRole: () {},
          onTogglePinRole: (String id) => toggledPinId = id,
          onClearRoleChat: (_) async {},
          onDeleteRole: (String id) async => deletedRoleId = id,
          onCreateGroup: () {},
        ),
      );

      // Pinned row gets tonal fill, unpinned row stays transparent.
      final pinnedTile = find.byKey(LunaChatListScreen.roleTileKey(secondCard.id));
      final normalTile = find.byKey(LunaChatListScreen.roleTileKey(defaultCard.id));
      final pinnedSurface = tester.widget<prism.PressSurface>(
        find.descendant(of: pinnedTile, matching: find.byType(prism.PressSurface)).first,
      );
      final normalSurface = tester.widget<prism.PressSurface>(
        find.descendant(of: normalTile, matching: find.byType(prism.PressSurface)).first,
      );
      expect(pinnedSurface.fill.a, greaterThan(0));
      expect(normalSurface.fill.a, 0);

      // Plus button opens prism_ui PopupMenu.
      await tester.tap(find.byKey(LunaChatListScreen.plusButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(LunaChatListScreen.plusMenuKey), findsOneWidget);
      expect(find.byType(prism.PopupMenu), findsOneWidget);
      await tester.tapAt(const Offset(20, 20));
      await tester.pumpAndSettle();
      expect(find.byKey(LunaChatListScreen.plusMenuKey), findsNothing);

      // Long-pressing a non-default role opens prism_ui contextual PopupMenu.
      await tester.longPress(pinnedTile);
      await tester.pumpAndSettle();
      expect(find.byKey(LunaChatListScreen.roleMenuKey), findsOneWidget);
      expect(find.text('取消置顶'), findsOneWidget);
      expect(find.text('清空聊天记录'), findsOneWidget);
      expect(find.text('删除角色'), findsOneWidget);

      await tester.tap(find.text('取消置顶'));
      await tester.pumpAndSettle();
      expect(toggledPinId, secondCard.id);

      // Deleting prompts destructive confirmation first.
      await tester.longPress(pinnedTile);
      await tester.pumpAndSettle();
      await tester.tap(find.text('删除角色'));
      await tester.pumpAndSettle();
      expect(find.text('删除「青禾」？'), findsOneWidget);
      await tester.tap(find.widgetWithText(prism.PressSurface, '删除'));
      await tester.pumpAndSettle();
      expect(deletedRoleId, secondCard.id);
    },
  );

  testWidgets(
    'Settings nickname editor and About Luna open prism_ui SnapSheet and persist edits',
    (WidgetTester tester) async {
      final api = _U2ProfileAndUpdateApi(nickname: '林知');
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      await LunaUserProfile.load();

      await _pumpWithPrismHost(
        tester,
        const SettingsScreen(embeddedInTab: true),
      );

      // Open nickname snap sheet, edit, and save.
      await tester.tap(find.byKey(SettingsScreen.nicknameKey));
      await tester.pumpAndSettle();
      expect(find.byType(LunaSheetDragHandle), findsOneWidget);
      final field = find.byKey(const Key('luna_user_nickname_edit'));
      expect(field, findsOneWidget);
      await tester.enterText(field, '晚风');
      await tester.tap(find.text('保存'));
      await tester.pumpAndSettle();
      expect(api.savedNicknames, <String>['晚风']);
      expect(find.text('晚风'), findsOneWidget);

      // Scroll to About Luna and open its snap sheet.
      final aboutRow = find.byKey(SettingsScreen.aboutRowKey);
      await tester.scrollUntilVisible(
        aboutRow,
        240,
        scrollable: find.byType(Scrollable).first,
      );
      await tester.pumpAndSettle();
      await tester.tap(aboutRow);
      await tester.pumpAndSettle();
      expect(find.byType(LunaSheetDragHandle), findsOneWidget);
      expect(find.text('作者 · younai666'), findsOneWidget);
      await tester.tap(find.text('好的'));
      await tester.pumpAndSettle();
      expect(find.text('作者 · younai666'), findsNothing);
    },
  );

  testWidgets(
    'Update island renders via prism_ui floating dialog and LunaSurface',
    (WidgetTester tester) async {
      const channel = MethodChannel('com.luna.luna/update');
      final messenger =
          TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(channel, (call) async {
        if (call.method == 'appInfo') {
          return <String, Object?>{
            'version': '1.0.9',
            'abis': <String>['arm64-v8a'],
            'cacheDir': '.',
            'canUpgradeFromGithub': true,
          };
        }
        return null;
      });
      addTearDown(() => messenger.setMockMethodCallHandler(channel, null));

      const release = LunaRelease(
        version: '1.1.0',
        notes: '## 更新说明\n- 全面升级 Material You 门面',
        apkName: 'Luna-1.1.0-arm64-v8a.apk',
        size: 1024,
        digest: '',
      );
      final api = _U2ProfileAndUpdateApi(
        updateResult: const LunaUpdateCheck(release: release),
      );
      addTearDown(LunaRustBridge.useMockMemoryApi(api));

      late BuildContext hostContext;
      await _pumpWithPrismHost(
        tester,
        Scaffold(
          body: Builder(
            builder: (BuildContext context) {
              hostContext = context;
              return const SizedBox.shrink();
            },
          ),
        ),
      );

      final Future<void> dialogFuture = checkAndShowLunaUpdate(
        hostContext,
        manual: true,
      );
      await tester.pumpAndSettle();
      expect(find.text('luna新版本更新啦！'), findsOneWidget);
      expect(find.text('v1.0.9 → v1.1.0'), findsOneWidget);
      expect(find.byType(LunaSurface), findsOneWidget);

      await tester.tap(find.text('暂不更新'));
      await tester.pumpAndSettle();
      await dialogFuture;
      expect(find.text('luna新版本更新啦！'), findsNothing);
    },
  );
}
