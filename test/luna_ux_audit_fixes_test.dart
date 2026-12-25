import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/luna_chat_list_screen.dart';
import 'package:luna/screens/luna_group_editor_screen.dart';
import 'package:luna/screens/model_config_controls.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';

Widget _wrapLiquidLight(Widget child) {
  final cfg = LunaRustBridge.appearanceConfig.value.copyWith(
    themeMode: 'light',
    surfaceStyle: 'liquid_glass',
    monetEnabled: false,
  );
  final resolved = LunaThemeResolver.resolve(
    cfg,
    platformBrightness: Brightness.light,
  );
  return LunaThemeScope(
    resolved: resolved,
    child: prism.Theme(
      data: resolved.prismTheme,
      child: MaterialApp(
        theme: resolved.materialTheme,
        home: Scaffold(
          body: LunaBackdropStyle(
            solidColor: resolved.homeBackgroundColor,
            adaptiveGlass: true,
            child: child,
          ),
        ),
      ),
    ),
  );
}

void main() {
  testWidgets(
    'showLunaPrismSnapSheet gives builder an inner context inside light liquid_glass backdrop',
    (tester) async {
      LunaGlassTone? seenTone;
      Color? seenForeground;

      await tester.pumpWidget(
        _wrapLiquidLight(
          Builder(
            builder: (context) => TextButton(
              onPressed: () {
                showLunaPrismSnapSheet<void>(
                  context: context,
                  builder: (innerContext, _) {
                    seenTone = LunaBackdropStyle.glassToneOf(innerContext);
                    seenForeground = LunaBackdropStyle.glassForegroundOf(
                      innerContext,
                    );
                    return const LunaPrismSheetContent(child: Text('sheet'));
                  },
                );
              },
              child: const Text('open'),
            ),
          ),
        ),
      );

      await tester.tap(find.text('open'));
      await tester.pumpAndSettle();

      expect(seenTone, LunaGlassTone.light);
      expect(seenForeground, LunaColors.ivoryForeground);
      expect(seenForeground, isNot(LunaColors.pureWhite));
    },
  );

  test(
    'DraftEndpointKeyBinding.retainIfSameOrigin reports when a cross-origin key is cleared',
    () {
      const originA = EndpointValidationDto(
        isValid: true,
        normalizedBaseUrl: 'https://api.example.com/v1',
        modelsEndpoint: 'https://api.example.com/v1/models',
        chatEndpoint: 'https://api.example.com/v1/chat/completions',
        errorMessage: '',
        isLoopback: false,
      );
      const originB = EndpointValidationDto(
        isValid: true,
        normalizedBaseUrl: 'https://other.example.net/v1',
        modelsEndpoint: 'https://other.example.net/v1/models',
        chatEndpoint: 'https://other.example.net/v1/chat/completions',
        errorMessage: '',
        isLoopback: false,
      );
      final binding = DraftEndpointKeyBinding();
      expect(binding.retainIfSameOrigin(originB), isFalse);

      binding.authorize('slot-1', originA);
      expect(binding.retainIfSameOrigin(originA), isFalse);
      expect(binding.authorizedSlotFor(originA), 'slot-1');

      expect(binding.retainIfSameOrigin(originB), isTrue);
      expect(binding.authorizedSlotFor(originB), isNull);
    },
  );

  testWidgets('LunaModelNetworkActions uses speaker icon for voice preview', (
    tester,
  ) async {
    await tester.pumpWidget(
      _wrapLiquidLight(
        LunaModelNetworkActions(
          fetchKey: const Key('f'),
          testKey: const Key('t'),
          fetching: false,
          testing: false,
          onFetch: () {},
          onTest: () {},
          preview: true,
          showFetch: false,
        ),
      ),
    );

    final icon = tester.widget<LunaSmoothGlyphIcon>(
      find.byType(LunaSmoothGlyphIcon),
    );
    expect(identical(icon.glyph, LunaGlyphs.speaker), isTrue);
    expect(find.text('试听'), findsOneWidget);
  });

  testWidgets(
    'LunaChatListScreen keeps openingStatement preview when pinned with no messages',
    (tester) async {
      final original = LunaRustBridge.personaLibrary.value;
      addTearDown(() => LunaRustBridge.personaLibrary.value = original);
      const card = CharacterCardDto(
        id: 'luna_test_pin',
        name: 'Luna',
        remarkName: '',
        description: '角色简介文字',
        characterSetting: '',
        relationshipBaseline: '',
        openingStatement: '刚才回放录音，发现一只猫',
        chatStyle: '',
        advancedPrompt: '',
        marks: '',
        avatarPath: '',
        isDefault: true,
        scene: '',
      );
      LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
        activeCardId: card.id,
        cards: const [card],
      );

      final resolved = LunaThemeResolver.resolve(
        LunaRustBridge.appearanceConfig.value.copyWith(
          themeMode: 'light',
          surfaceStyle: 'standard',
          monetEnabled: false,
        ),
        platformBrightness: Brightness.light,
      );
      await tester.pumpWidget(
        LunaThemeScope(
          resolved: resolved,
          child: prism.Theme(
            data: resolved.prismTheme,
            child: MaterialApp(
              theme: resolved.materialTheme,
              home: LunaChatListScreen(
                conversations: const [
                  LunaConversationSummary(
                    id: 'conv_pinned_empty',
                    title: 'Luna',
                    characterCardId: 'luna_test_pin',
                    isPinned: true,
                  ),
                ],
                conversationPreview: (_) => (message: null, lastAtMs: null),
                draftPreviewFor: (_) => null,
                onOpenRole: (_) {},
                onCreateRole: () {},
                onTogglePinRole: (_) {},
                onClearRoleChat: (_) async {},
                onDeleteRole: (_) async {},
              ),
            ),
          ),
        ),
      );

      expect(find.text('刚才回放录音，发现一只猫'), findsOneWidget);
      expect(find.text('角色简介文字'), findsNothing);
    },
  );

  testWidgets(
    'LunaGroupEditorScreen explains minimum 2 members before confirming',
    (tester) async {
      final resolved = LunaThemeResolver.resolve(
        LunaRustBridge.appearanceConfig.value.copyWith(
          themeMode: 'light',
          surfaceStyle: 'standard',
          monetEnabled: false,
        ),
        platformBrightness: Brightness.light,
      );
      await tester.pumpWidget(
        LunaThemeScope(
          resolved: resolved,
          child: prism.Theme(
            data: resolved.prismTheme,
            child: MaterialApp(
              theme: resolved.materialTheme,
              home: const LunaGroupEditorScreen.create(),
            ),
          ),
        ),
      );

      expect(find.text('至少选择 2 位角色才能发起群聊'), findsOneWidget);
    },
  );

  testWidgets(
    'PersonaScreen uses zero raw Icon widgets and preserves achromatic pure-black OLED surfaces',
    (tester) async {
      final resolved = LunaThemeResolver.resolve(
        LunaRustBridge.appearanceConfig.value.copyWith(
          themeMode: 'dark',
          surfaceStyle: 'standard',
          pureBlack: true,
          monetEnabled: false,
        ),
        platformBrightness: Brightness.dark,
      );
      await tester.pumpWidget(
        LunaThemeScope(
          resolved: resolved,
          child: prism.Theme(
            data: resolved.prismTheme,
            child: MaterialApp(
              theme: resolved.materialTheme,
              home: const PersonaScreen(isCreating: true),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byType(Icon), findsNothing);
      final bg = resolved.homeBackgroundColor;
      expect((bg.r * 255).round(), (bg.g * 255).round());
      expect((bg.g * 255).round(), (bg.b * 255).round());
      expect(resolved.prismTheme.colorScheme.surface, bg);
    },
  );
}
