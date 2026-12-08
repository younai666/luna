import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_user_profile.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';

class _UserProfileApi extends Fake implements RustLibApi {
  _UserProfileApi({required this.gender});

  String gender;
  final genderWrites = <String>[];

  @override
  Future<String> crateApiGroupChatGetUserNickname() async => '白茶';

  @override
  Future<String> crateApiGroupChatGetUserGender() async => gender;

  @override
  Future<String> crateApiGroupChatSetUserGender({
    required String gender,
  }) async {
    genderWrites.add(gender);
    return this.gender = gender;
  }
}

void main() {
  for (final (background, storedGender) in [
    (LunaColors.warmIvoryArgb, ''),
    (LunaColors.pureBlack.toARGB32(), '女'),
  ]) {
    testWidgets('profile gender selection with background $background', (
      tester,
    ) async {
      final api = _UserProfileApi(gender: storedGender);
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      final appearance = LunaRustBridge.appearanceConfig;
      final original = appearance.value;
      appearance.value = AppearanceConfigDto(
        presetId: original.presetId,
        accentColor: original.accentColor,
        chatBgColor: original.chatBgColor,
        chatBgImagePath: '',
        settingsBgColor: background,
        settingsBgImagePath: '',
        userBubbleColor: original.userBubbleColor,
        aiBubbleColor: original.aiBubbleColor,
      );
      addTearDown(() => appearance.value = original);
      await LunaUserProfile.load();

      const accent = Colors.teal;
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(accentColor: accent),
          home: const SettingsScreen(embeddedInTab: true),
        ),
      );
      await tester.pumpAndSettle();

      final nickname = find.byKey(SettingsScreen.nicknameKey);
      final gender = find.byKey(SettingsScreen.genderKey);
      final card = find.ancestor(
        of: nickname,
        matching: find.byType(LiquidGlassCard),
      );
      final male = find.descendant(of: gender, matching: find.text('男'));
      final female = find.descendant(of: gender, matching: find.text('女'));
      int selectedIndex() =>
          tester.widget<LunaSlidingLiquidSegment>(gender).selectedIndex;

      expect(
        find.descendant(of: nickname, matching: find.text('白茶')),
        findsOneWidget,
      );
      expect(find.descendant(of: card, matching: gender), findsOneWidget);
      expect(
        find.descendant(of: card, matching: find.byType(LunaGlassCardDivider)),
        findsOneWidget,
      );
      expect(
        tester.getBottomLeft(nickname).dy,
        lessThan(tester.getTopLeft(gender).dy),
      );
      expect(selectedIndex(), storedGender.isEmpty ? -1 : 1);
      expect(
        tester.widget<LunaSlidingLiquidSegment>(gender).accent,
        LunaColors.accentOnFill(accent, Color(background)),
      );

      await tester.tap(male);
      await tester.pumpAndSettle();
      expect(selectedIndex(), 0);
      await tester.tap(female);
      await tester.pumpAndSettle();
      expect(selectedIndex(), 1);
      await tester.tap(female);
      await tester.pumpAndSettle();
      expect(selectedIndex(), -1);
      expect(api.genderWrites, ['男', '女', '']);

      await tester.tap(male);
      await tester.tap(male);
      await tester.pumpAndSettle();
      expect(api.genderWrites, ['男', '女', '', '男', '']);
      expect(selectedIndex(), -1);
      expect(tester.takeException(), isNull);
    });
  }
}
