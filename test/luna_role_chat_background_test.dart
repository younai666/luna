import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/screens/role_chat_background_screen.dart';
import 'package:luna/screens/role_settings_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';

void main() {
  tearDown(() {
    LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance;
    LunaRustBridge.roleChatBackgrounds.value =
        const <String, RoleChatBackgroundDto>{};
  });

  test('effectiveChatAppearance isolates per-role color and wallpaper overrides', () {
    final base = lunaDefaultAppearance.copyWith(
      chatBgColor: 0xFF101010,
      chatBgImagePath: 'wallpapers/global.img',
      chatWallpaperSeed: 0xFF112233,
      customColorMask: 0,
    );

    // Null override inherits global chat background unchanged.
    expect(effectiveChatAppearance(base, null), base);

    // Image override swaps path and seed without mutating base or home seed.
    const roleImg = RoleChatBackgroundDto(
      chatBgColor: 0,
      chatBgImagePath: 'wallpapers/role_a.img',
      chatWallpaperSeed: 0xFF2E7D32,
    );
    final appliedImg = effectiveChatAppearance(base, roleImg);
    expect(appliedImg.chatBgImagePath, 'wallpapers/role_a.img');
    expect(appliedImg.chatWallpaperSeed, 0xFF2E7D32);
    expect(appliedImg.settingsBgImagePath, base.settingsBgImagePath);
    expect(appliedImg.homeWallpaperSeed, base.homeWallpaperSeed);

    // Solid color override clears wallpaper image/seed and sets chatBg mask bit.
    const roleColor = RoleChatBackgroundDto(
      chatBgColor: 0x00442266,
      chatBgImagePath: '',
      chatWallpaperSeed: 0,
    );
    final appliedColor = effectiveChatAppearance(base, roleColor);
    expect(appliedColor.chatBgImagePath, '');
    expect(appliedColor.chatWallpaperSeed, 0);
    expect(appliedColor.chatBgColor, 0xFF442266);
    expect(appliedColor.isCustomColor(LunaCustomColorBit.chatBg), isTrue);
  });

  testWidgets('LunaPageBackdrop scopes chat backgrounds per cardId', (
    tester,
  ) async {
    final base = lunaDefaultAppearance.copyWith(
      themeMode: 'dark',
      chatBgColor: 0xFF121212,
      customColorMask: LunaCustomColorBit.chatBg,
    );
    LunaRustBridge.appearanceConfig.value = base;
    LunaRustBridge.roleChatBackgrounds.value = const {
      'card_a': RoleChatBackgroundDto(
        chatBgColor: 0xFF1F3A5F,
        chatBgImagePath: '',
        chatWallpaperSeed: 0,
      ),
      'card_b': RoleChatBackgroundDto(
        chatBgColor: 0xFF5F1F3A,
        chatBgImagePath: '',
        chatWallpaperSeed: 0,
      ),
    };

    LunaResolvedTheme? themeA;
    LunaResolvedTheme? themeB;
    LunaResolvedTheme? themeGroup;

    await tester.pumpWidget(
      MaterialApp(
        home: LunaPrismHost(
          resolved: LunaThemeResolver.resolve(
            base,
            platformBrightness: Brightness.dark,
          ),
          child: Column(
            children: [
              Expanded(
                child: LunaPageBackdrop(
                  isChat: true,
                  cardId: 'card_a',
                  child: Builder(
                    builder: (context) {
                      themeA = LunaThemeScope.of(context);
                      return const SizedBox.expand();
                    },
                  ),
                ),
              ),
              Expanded(
                child: LunaPageBackdrop(
                  isChat: true,
                  cardId: 'card_b',
                  child: Builder(
                    builder: (context) {
                      themeB = LunaThemeScope.of(context);
                      return const SizedBox.expand();
                    },
                  ),
                ),
              ),
              Expanded(
                child: LunaPageBackdrop(
                  isChat: true,
                  child: Builder(
                    builder: (context) {
                      themeGroup = LunaThemeScope.of(context);
                      return const SizedBox.expand();
                    },
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    expect(themeA!.chatBackgroundColor, const Color(0xFF1F3A5F));
    expect(themeB!.chatBackgroundColor, const Color(0xFF5F1F3A));
    expect(themeGroup!.chatBackgroundColor, const Color(0xFF121212));
  });

  testWidgets(
    'RoleSettingsScreen opens RoleChatBackgroundScreen to set and reset color',
    (tester) async {
      final cardId = LunaRustBridge.activeCharacterCard.id;
      final resolved = LunaThemeResolver.resolve(
        lunaDefaultAppearance,
        platformBrightness: Brightness.dark,
      );
      await tester.pumpWidget(
        MaterialApp(
          home: LunaPrismHost(
            resolved: resolved,
            child: RoleSettingsScreen(cardId: cardId),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byKey(RoleSettingsScreen.chatBackgroundRowKey), findsOneWidget);
      expect(find.text('默认'), findsOneWidget);

      await tester.tap(find.byKey(RoleSettingsScreen.chatBackgroundRowKey));
      await tester.pumpAndSettle();
      expect(find.byKey(RoleChatBackgroundScreen.screenKey), findsOneWidget);

      await tester.tap(
        find.byKey(const ValueKey('role_bg_${LunaColors.defaultBackgroundArgb}')),
      );
      await tester.pumpAndSettle();
      expect(
        LunaRustBridge.roleChatBackgroundFor(cardId)?.chatBgColor,
        LunaColors.defaultBackgroundArgb,
      );
      expect(find.byKey(RoleChatBackgroundScreen.resetButtonKey), findsOneWidget);

      await tester.tap(find.byKey(RoleChatBackgroundScreen.resetButtonKey));
      await tester.pumpAndSettle();
      expect(LunaRustBridge.roleChatBackgroundFor(cardId), isNull);

      await tester.tap(find.byType(LunaGlassPageHeader).first);
    },
  );
}
