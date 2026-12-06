import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/main.dart';
import 'package:luna/luna_chat_screen.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/screens/proactive_settings_screen.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/screens/startup_agreement.dart';
import 'package:luna/services/luna_background_bridge.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_glass_switch.dart';
import 'package:luna/widgets/luna_icons.dart';

void main() {
  final messenger =
      TestWidgetsFlutterBinding.ensureInitialized().defaultBinaryMessenger;
  const vaultChannel = MethodChannel('com.luna.luna/vault');
  const bgChannel = MethodChannel('com.luna.luna/background');

  setUp(() {
    LunaBackgroundBridge.resetForTest();
    LunaBackgroundBridge.isAndroidOverride = true;
    messenger.setMockMethodCallHandler(vaultChannel, (call) async {
      if (call.method == 'loadAgreementVersion') {
        return LunaStartupAgreement.version;
      }
      return null;
    });
  });

  tearDown(() {
    LunaBackgroundBridge.resetForTest();
    messenger.setMockMethodCallHandler(vaultChannel, null);
    messenger.setMockMethodCallHandler(bgChannel, null);
  });

  testWidgets('我 and 特殊 show level-appropriate rows in light and dark themes', (
    tester,
  ) async {
    final originalAppearance = LunaRustBridge.appearanceConfig.value;
    addTearDown(() {
      LunaRustBridge.appearanceConfig.value = originalAppearance;
    });

    messenger.setMockMethodCallHandler(bgChannel, (call) async => null);

    for (final bgColor in [
      LunaColors.warmIvoryArgb,
      LunaColors.defaultBackgroundArgb,
    ]) {
      LunaRustBridge.appearanceConfig.value = AppearanceConfigDto(
        presetId: lunaDefaultAppearance.presetId,
        accentColor: lunaDefaultAppearance.accentColor,
        chatBgColor: bgColor,
        chatBgImagePath: '',
        settingsBgColor: bgColor,
        settingsBgImagePath: '',
        userBubbleColor: lunaDefaultAppearance.userBubbleColor,
        aiBubbleColor: lunaDefaultAppearance.aiBubbleColor,
      );

      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: const SettingsScreen(embeddedInTab: true),
        ),
      );
      await tester.pumpAndSettle();

      final appearanceRect = tester.getRect(
        find.byKey(SettingsScreen.appearanceEntryKey),
      );
      final specialEntry = find.byKey(SettingsScreen.specialEntryKey);
      final specialRect = tester.getRect(specialEntry);
      final updateRect = tester.getRect(
        find.byKey(const Key('luna_settings_update')),
      );

      expect(specialRect.top, greaterThan(appearanceRect.bottom));
      expect(updateRect.top, greaterThan(specialRect.bottom));
      expect(specialRect.size, appearanceRect.size);
      expect(specialRect.left, appearanceRect.left);
      expect(find.text('特殊'), findsOneWidget);
      expect(find.text('AI主动发消息'), findsNothing);
      expect(
        find.descendant(
          of: specialEntry,
          matching: find.byWidgetPredicate(
            (w) =>
                w is LunaGlyph &&
                w.drawsSameGlyph(const LunaGlyph.sparkleStar()),
          ),
        ),
        findsOneWidget,
      );

      await tester.tap(specialEntry);
      await tester.pumpAndSettle();
      expect(find.byKey(SpecialSettingsScreen.screenKey), findsOneWidget);
      expect(find.text('特殊'), findsOneWidget);
      expect(find.text('AI主动发消息'), findsOneWidget);
      expect(find.text('已关闭'), findsOneWidget);
      expect(
        find.byWidgetPredicate(
          (w) =>
              w is LunaGlyph && w.drawsSameGlyph(const LunaGlyph.proactive()),
        ),
        findsOneWidget,
      );
      await tester.tap(find.byKey(SpecialSettingsScreen.backButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(SettingsScreen.screenKey), findsOneWidget);
    }
  });

  testWidgets(
    'Proactive settings sync role switches and refresh system permissions on resume',
    (tester) async {
      final calls = <MethodCall>[];
      bool notifGranted = false;
      bool batteryIgnored = false;
      bool keepalive = false;

      messenger.setMockMethodCallHandler(bgChannel, (call) async {
        calls.add(call);
        switch (call.method) {
          case 'getNotificationPermissionStatus':
            return <String, Object?>{
              'granted': notifGranted,
              'canRequest': true,
              'shouldShowRationale': false,
            };
          case 'requestNotificationPermission':
            notifGranted = true;
            return true;
          case 'isIgnoringBatteryOptimizations':
            return batteryIgnored;
          case 'openBatteryPermissionSettings':
            return true;
          case 'isEnhancedKeepaliveEnabled':
            return keepalive;
          case 'setEnhancedKeepaliveEnabled':
            keepalive = call.arguments == true;
            return keepalive;
          default:
            return null;
        }
      });

      final originalLib = LunaRustBridge.personaLibrary.value;
      final defaultCard = originalLib.cards.first;
      LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
        activeCardId: defaultCard.id,
        cards: [
          defaultCard,
          const CharacterCardDto(
            id: 'role_b',
            name: '苏晚',
            remarkName: '',
            description: '温柔插画师',
            characterSetting: '',
            openingStatement: '',
            chatStyle: '',
            advancedPrompt: '',
            marks: '',
            avatarPath: '',
            isDefault: false,
            scene: '',
          ),
        ],
      );
      addTearDown(() async {
        await LunaRustBridge.setRoleProactiveEnabled(defaultCard.id, false);
        await LunaRustBridge.setRoleProactiveEnabled('role_b', false);
        LunaRustBridge.personaLibrary.value = originalLib;
      });

      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: const SettingsScreen(embeddedInTab: true),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(SettingsScreen.specialEntryKey));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(SpecialSettingsScreen.proactiveEntryKey));
      await tester.pumpAndSettle();
      expect(find.byKey(ProactiveSettingsScreen.screenKey), findsOneWidget);

      // All per-role switches and keepalive switch default to OFF.
      final defaultSwitch = tester.widget<LunaGlassSwitch>(
        find.byKey(ProactiveSettingsScreen.roleSwitchKey(defaultCard.id)),
      );
      final roleBSwitch = tester.widget<LunaGlassSwitch>(
        find.byKey(ProactiveSettingsScreen.roleSwitchKey('role_b')),
      );
      final keepaliveSwitch = tester.widget<LunaGlassSwitch>(
        find.byKey(ProactiveSettingsScreen.keepaliveSwitchKey),
      );
      expect(defaultSwitch.value, isFalse);
      expect(roleBSwitch.value, isFalse);
      expect(keepaliveSwitch.value, isFalse);

      // Toggle role_b ON -> syncs schedule independently while defaultCard stays OFF.
      await tester.tap(
        find.byKey(ProactiveSettingsScreen.roleSwitchKey('role_b')),
      );
      await tester.pumpAndSettle();
      expect(
        tester
            .widget<LunaGlassSwitch>(
              find.byKey(ProactiveSettingsScreen.roleSwitchKey('role_b')),
            )
            .value,
        isTrue,
      );
      expect(
        tester
            .widget<LunaGlassSwitch>(
              find.byKey(ProactiveSettingsScreen.roleSwitchKey(defaultCard.id)),
            )
            .value,
        isFalse,
      );
      expect(
        calls.any(
          (c) =>
              c.method == 'syncProactiveSchedule' &&
              (c.arguments as Map)['cardId'] == 'role_b' &&
              (c.arguments as Map)['enabled'] == true,
        ),
        isTrue,
      );

      // Tap notification row -> requests permission & updates to 已开启.
      await tester.tap(find.byKey(ProactiveSettingsScreen.notificationRowKey));
      await tester.pumpAndSettle();
      expect(find.text('已开启'), findsOneWidget);

      final guide = find.byKey(ProactiveSettingsScreen.batteryGuideKey);
      expect(find.text('未允许'), findsOneWidget);
      expect(guide, findsOneWidget);
      expect(find.textContaining('允许不受电池优化限制'), findsOneWidget);
      await tester.tap(find.byKey(ProactiveSettingsScreen.batteryRowKey));
      await tester.pumpAndSettle();
      expect(
        calls.where((c) => c.method == 'openBatteryPermissionSettings'),
        hasLength(1),
      );

      // The user changes both permissions in system settings.
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
      batteryIgnored = true;
      notifGranted = false;
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      await tester.pumpAndSettle();
      expect(find.text('已允许'), findsOneWidget);
      expect(guide, findsNothing);
      expect(find.text('去开启'), findsOneWidget);

      // Toggle enhanced keepalive ON.
      await tester.tap(find.byKey(ProactiveSettingsScreen.keepaliveSwitchKey));
      await tester.pumpAndSettle();
      expect(
        tester
            .widget<LunaGlassSwitch>(
              find.byKey(ProactiveSettingsScreen.keepaliveSwitchKey),
            )
            .value,
        isTrue,
      );

      await tester.tap(find.byKey(ProactiveSettingsScreen.backButtonKey));
      await tester.pumpAndSettle();
      expect(find.text('已开启 1 个'), findsOneWidget);
    },
  );

  testWidgets(
    'PersonaScreen edits and saves optional 场景 field and opens AI 帮写场景 overlay',
    (tester) async {
      final defaultCard = LunaRustBridge.activeCharacterCard;
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: PersonaScreen(cardId: defaultCard.id),
        ),
      );
      await tester.pumpAndSettle();

      await tester.scrollUntilVisible(
        find.byKey(PersonaScreen.sceneFieldKey),
        200,
        scrollable: find.byType(Scrollable).first,
      );
      await tester.pumpAndSettle();
      expect(find.text('场景'), findsOneWidget);
      expect(find.text('选填'), findsOneWidget);
      expect(find.byKey(PersonaScreen.aiSceneButtonKey), findsOneWidget);

      await tester.enterText(
        find.byKey(PersonaScreen.sceneFieldKey),
        '住在老街公寓，周末爱逛花市与旧书店。',
      );
      await tester.pump();
      await tester.tap(find.byKey(PersonaScreen.saveButtonKey));
      await tester.pumpAndSettle();
      expect(
        LunaRustBridge.sceneForCard(defaultCard.id),
        '住在老街公寓，周末爱逛花市与旧书店。',
      );

      // Open AI 帮写场景 overlay smoothly.
      await tester.tap(find.byKey(PersonaScreen.aiSceneButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(PersonaScreen.aiSceneDialogKey), findsOneWidget);
      expect(find.byKey(PersonaScreen.aiSceneHintFieldKey), findsOneWidget);
      expect(find.byKey(PersonaScreen.aiSceneGenerateButtonKey), findsOneWidget);
      await tester.tap(find.text('取消'));
      await tester.pumpAndSettle();
      expect(find.byKey(PersonaScreen.aiSceneDialogKey), findsNothing);
    },
  );

  testWidgets(
    'Cold and warm notification deep-links navigate to target role chat and report foreground role',
    (tester) async {
      final calls = <MethodCall>[];
      final originalLib = LunaRustBridge.personaLibrary.value;
      final defaultCard = originalLib.cards.first;
      LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
        activeCardId: defaultCard.id,
        cards: [
          defaultCard,
          const CharacterCardDto(
            id: 'role_deep',
            name: '林雾',
            remarkName: '',
            description: '',
            characterSetting: '',
            openingStatement: '',
            chatStyle: '',
            advancedPrompt: '',
            marks: '',
            avatarPath: '',
            isDefault: false,
            scene: '',
          ),
        ],
      );
      addTearDown(() => LunaRustBridge.personaLibrary.value = originalLib);

      messenger.setMockMethodCallHandler(bgChannel, (call) async {
        calls.add(call);
        if (call.method == 'consumeInitialDeepLink') {
          return 'role_deep';
        }
        return null;
      });

      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();

      // Cold launch deep-link opened role_deep chat directly and reported active role.
      expect(find.byKey(LunaChatScreen.screenKey), findsOneWidget);
      expect(find.text('林雾'), findsOneWidget);
      expect(
        calls.any(
          (c) =>
              c.method == 'clearRoleNotification' &&
              c.arguments == 'role_deep',
        ),
        isTrue,
      );
      expect(
        calls.any(
          (c) =>
              c.method == 'setActiveForegroundRole' &&
              c.arguments == 'role_deep',
        ),
        isTrue,
      );

      // Warm launch deep-link to defaultCard switches directly to defaultCard chat.
      final payload = const StandardMethodCodec().encodeMethodCall(
        MethodCall('onNotificationDeepLink', defaultCard.id),
      );
      await messenger.handlePlatformMessage(
        'com.luna.luna/background',
        payload,
        (_) {},
      );
      await tester.pumpAndSettle();

      expect(find.text(defaultCard.name), findsOneWidget);
      expect(
        calls.any(
          (c) =>
              c.method == 'setActiveForegroundRole' &&
              c.arguments == defaultCard.id,
        ),
        isTrue,
      );

      // Backgrounding clears active foreground role so notifications aren't suppressed.
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.paused);
      await tester.pump();
      expect(
        calls.lastWhere((c) => c.method == 'setActiveForegroundRole').arguments,
        isNull,
      );
    },
  );
}
