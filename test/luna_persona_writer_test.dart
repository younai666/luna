import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';

const _personaHint = Key('luna_persona_ai_persona_hint');
const _personaPreview = Key('luna_persona_ai_persona_preview');

PersonaDraftResultDto _result(String text) => PersonaDraftResultDto(
  ok: true,
  personaText: text,
  errorMessage: '',
  usedModel: 'test-model',
);

class _RequestTrackingApi extends RustLibApi {
  int started = 0;
  final cancelled = <int>[];

  @override
  int crateApiLunaCoreStartLunaRequest() => ++started;

  @override
  void crateApiLunaCoreCancelLunaRequest({required int id}) =>
      cancelled.add(id);

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

Future<void> _edit(WidgetTester tester, Key key, String text) async {
  final field = find.byKey(key);
  await Scrollable.ensureVisible(tester.element(field), alignment: .45);
  await tester.pumpAndSettle();
  await tester.enterText(field, text);
  await tester.pumpAndSettle();
}

Future<void> _openWriter(WidgetTester tester, Key key) async {
  final button = find.byKey(key);
  await Scrollable.ensureVisible(tester.element(button), alignment: .45);
  await tester.pumpAndSettle();
  await tester.tap(button);
  await tester.pumpAndSettle();
}

void main() {
  tearDown(() => LunaRustBridge.personaWriterOverrideForTest = null);

  testWidgets('both writers share a clear glass dialog on a new card', (
    tester,
  ) async {
    PersonaDraftRequestDto? request;
    LunaRustBridge.personaWriterOverrideForTest = (input) async {
      request = input;
      return _result('闻溪在旧船坞旁修复海图，桌角总压着一枚铜罗盘。');
    };
    await tester.pumpWidget(
      MaterialApp(
        theme: buildLunaTheme(),
        home: const PersonaScreen(isCreating: true),
      ),
    );
    await tester.pumpAndSettle();
    await _openWriter(tester, PersonaScreen.aiSceneButtonKey);
    final sceneDialog = find.byKey(PersonaScreen.aiSceneDialogKey);
    final sceneGlass = tester.widget<LiquidGlassCard>(
      find.descendant(of: sceneDialog, matching: find.byType(LiquidGlassCard)),
    );
    expect(sceneGlass.fillOpacity, 0);
    expect(sceneGlass.overlayStyle, LiquidGlassOverlayStyle.frosted);
    expect(sceneGlass.child, isA<SingleChildScrollView>());
    await tester.tap(find.text('取消'));
    await tester.pumpAndSettle();

    await _openWriter(tester, PersonaScreen.aiPersonaButtonKey);
    final personaDialog = find.byKey(PersonaScreen.aiPersonaDialogKey);
    final personaGlass = tester.widget<LiquidGlassCard>(
      find.descendant(
        of: personaDialog,
        matching: find.byType(LiquidGlassCard),
      ),
    );
    expect(personaGlass.fillOpacity, sceneGlass.fillOpacity);
    expect(personaGlass.frostStrength, sceneGlass.frostStrength);
    expect(personaGlass.rimIntensity, sceneGlass.rimIntensity);
    expect(personaGlass.overlayStyle, sceneGlass.overlayStyle);
    expect(personaGlass.child, isA<SingleChildScrollView>());

    await tester.tap(find.text('开始生成'));
    await tester.pumpAndSettle();
    expect(request?.cardId, isNull);
    expect(request?.currentPersona, isEmpty);
    expect(request?.previousPersona, isNull);
    expect(find.byKey(_personaPreview), findsOneWidget);
  });

  testWidgets(
    'polishes unsaved edits, keeps the seed on another version, and saves the applied draft',
    (tester) async {
      final library = LunaRustBridge.personaLibrary.value;
      final card = LunaRustBridge.activeCharacterCard;
      addTearDown(() => LunaRustBridge.personaLibrary.value = library);
      const seed = '我是你的旧友。涉及私事，等你开口。';
      const first = '第一版从修图的声音讲起。';
      const second = '第二版从晚上收起铜罗盘讲起。';
      final requests = <PersonaDraftRequestDto>[];
      LunaRustBridge.personaWriterOverrideForTest = (request) async {
        requests.add(request);
        return _result(request.previousPersona == null ? first : second);
      };
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: PersonaScreen(cardId: card.id),
        ),
      );
      await tester.pumpAndSettle();
      await _edit(tester, PersonaScreen.nameFieldKey, '闻溪');
      await _edit(tester, PersonaScreen.descriptionFieldKey, '海图修复师');
      await _edit(tester, PersonaScreen.promptFieldKey, seed);
      await _edit(tester, PersonaScreen.sceneFieldKey, '旧船坞');
      await _edit(tester, PersonaScreen.chatStyleFieldKey, '声音很轻');
      await _openWriter(tester, PersonaScreen.aiPersonaButtonKey);
      await tester.enterText(find.byKey(_personaHint), '保留铜罗盘');
      await tester.tap(find.text('润色人设'));
      await tester.pumpAndSettle();
      expect(
        requests.single,
        PersonaDraftRequestDto(
          cardId: card.id,
          name: '闻溪',
          description: '海图修复师',
          scene: '旧船坞',
          chatStyle: '声音很轻',
          currentPersona: seed,
          userHint: '保留铜罗盘',
        ),
      );
      expect(find.text(first), findsOneWidget);
      await tester.tap(find.text('换一版'));
      await tester.pumpAndSettle();
      expect(requests.last.previousPersona, first);
      expect(requests.last.currentPersona, seed);
      expect(requests.last.userHint, '保留铜罗盘');
      expect(find.text(second), findsOneWidget);
      expect(
        LunaRustBridge.characterCard(card.id)?.characterSetting,
        card.characterSetting,
      );

      await tester.tap(find.text('填入核心人设'));
      await tester.pumpAndSettle();
      expect(
        tester
            .widget<TextField>(find.byKey(PersonaScreen.promptFieldKey))
            .controller
            ?.text,
        second,
      );
      await tester.tap(find.byKey(PersonaScreen.saveButtonKey));
      await tester.pumpAndSettle();
      expect(LunaRustBridge.characterCard(card.id)?.characterSetting, second);
      expect(LunaRustBridge.sceneForCard(card.id), '旧船坞');
    },
  );

  testWidgets(
    'dismissing the writer cancels the in-flight request before the exit animation finishes',
    (tester) async {
      final api = _RequestTrackingApi();
      final restore = LunaRustBridge.useMockMemoryApi(api);
      addTearDown(restore);
      final flight = Completer<PersonaDraftResultDto>();
      LunaRustBridge.personaWriterOverrideForTest = (_) => flight.future;
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: const PersonaScreen(isCreating: true),
        ),
      );
      await tester.pumpAndSettle();
      await _openWriter(tester, PersonaScreen.aiPersonaButtonKey);
      await tester.tap(find.text('开始生成'));
      await tester.pumpAndSettle();
      expect(api.started, 1);
      await tester.tap(find.text('取消'));
      expect(api.cancelled, [1]);
      flight.complete(_result('晚到的预览'));
      await tester.pumpAndSettle();
      expect(api.cancelled, [1]);
      expect(find.text('晚到的预览'), findsNothing);
      expect(find.byKey(PersonaScreen.aiPersonaDialogKey), findsNothing);
    },
  );
}
