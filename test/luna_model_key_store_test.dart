import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/screens/model_config_controls.dart';
import 'package:luna/services/luna_model_keys.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_model_key_island.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const channel = MethodChannel('com.luna.luna/vault');
  final messenger =
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
  late Map<String, Map<String, Object>> disk;
  late bool failWrite;
  late int writes;

  setUp(() {
    disk = {};
    failWrite = false;
    writes = 0;
    messenger.setMockMethodCallHandler(channel, (call) async {
      final args = call.arguments as Map;
      final slot = args['slot'] as String;
      switch (call.method) {
        case 'loadApiKeySet':
          return disk[slot] ?? const <String, Object>{};
        case 'saveApiKeySet':
          if (failWrite) throw PlatformException(code: 'VAULT_WRITE_FAILED');
          writes++;
          disk[slot] = {'version': 3, 'value': args['secret'] as String};
          return true;
        default:
          throw MissingPluginException(call.method);
      }
    });
  });

  tearDown(() => messenger.setMockMethodCallHandler(channel, null));

  LunaModelKeyStore store(LunaModelKeyScope scope) =>
      LunaModelKeyStore(scope, onPoolChanged: (_, _, _) {});

  test(
    'legacy selection and opaque slot IDs survive vault writes and reopen',
    () async {
      disk['text'] = {
        'version': 2,
        'value': jsonEncode({
          'keys': ['sk-fixture-text1111', 'sk-fixture-text2222'],
          'active': 1,
        }),
      };
      disk['image'] = {'version': 1, 'value': 'sk-fixture-image2222'};
      final text = store(LunaModelKeyScope.text);
      final image = store(LunaModelKeyScope.image);
      await Future.wait([text.load(), image.load()]);
      final legacy = text.legacySlot!;
      expect(text.selectionFor(legacy)!.activeIndex, 1);
      expect(image.selectionFor(image.legacySlot)!.activeIndex, 0);
      expect(writes, 0);

      final newSlot = await text.add('sk-fixture-text3333');
      expect(await text.add('sk-fixture-text3333'), newSlot);
      await text.remove(text.selectionFor(legacy)!.slotIds.first);
      expect(text.selectionFor(legacy)!.activeIndex, 0);
      expect(text.selectionFor(newSlot)!.activeIndex, 1);
      final reopened = store(LunaModelKeyScope.text);
      await reopened.load();
      expect(reopened.legacySlot, legacy);
      expect(reopened.selectionFor(newSlot)!.previews, [
        'sk-f••••••2222',
        'sk-f••••••3333',
      ]);
      expect(reopened.selectionFor(newSlot)!.activeIndex, 1);
      expect(image.selectionFor(image.legacySlot)!.previews, [
        'sk-f••••••2222',
      ]);
    },
  );

  test(
    'failed reads and writes never publish or overwrite a key set',
    () async {
      disk['text'] = {'version': 2, 'value': '{invalid fixture'};
      final text = store(LunaModelKeyScope.text);
      await expectLater(text.load(), throwsFormatException);
      expect(text.selectionFor(null), isNull);
      expect(writes, 0);

      disk['text'] = {'version': 1, 'value': 'synthetic-legacy-key'};
      await text.load();
      failWrite = true;
      await expectLater(
        text.add('synthetic-new-key'),
        throwsA(isA<PlatformException>()),
      );
      expect(text.selectionFor(text.legacySlot)!.previews, hasLength(1));
      expect(writes, 0);
      failWrite = false;
      final slot = await text.add('synthetic-new-key');
      expect(text.selectionFor(slot)!.previews, hasLength(2));
      expect(text.selectionFor(slot)!.activeIndex, 1);
    },
  );

  testWidgets('a model key is deleted only after confirmation', (tester) async {
    disk['image'] = {'version': 1, 'value': 'sk-fixture-image2222'};
    final controller = TextEditingController();
    addTearDown(controller.dispose);
    await tester.pumpWidget(
      MaterialApp(
        theme: buildLunaTheme(),
        home: Scaffold(
          body: LunaModelKeyIsland(
            scope: LunaModelKeyScope.image,
            controller: controller,
            fieldKey: const Key('synthetic-key-field'),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(LunaModelKeyIsland.toggleKey));
    await tester.pumpAndSettle();
    final deleteKey = find.byTooltip('删除密钥');
    expect(deleteKey, findsOneWidget);
    await tester.tap(deleteKey);
    await tester.pumpAndSettle();
    expect(find.text('删除此密钥？'), findsOneWidget);
    expect(writes, 0);

    await tester.tap(find.text('取消'));
    await tester.pumpAndSettle();
    expect(deleteKey, findsOneWidget);
    expect(writes, 0);

    await tester.tap(deleteKey);
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(prism.PressSurface, '删除'));
    await tester.pumpAndSettle();
    expect(deleteKey, findsNothing);
    expect(writes, 1);
    expect(jsonDecode(disk['image']!['value']! as String), {
      'keys': <Object?>[],
      'active': null,
      'ids': <Object?>[],
      'legacy': null,
    });
  });

  test('readSecret resolves only existing opaque key slots', () async {
    disk['text'] = {
      'version': 2,
      'value': jsonEncode({
        'keys': ['synthetic-secret-one', 'synthetic-secret-two'],
        'active': 0,
      }),
    };
    final text = store(LunaModelKeyScope.text);
    await text.load();
    final ids = text.selectionFor(null)!.slotIds;
    expect(await text.readSecret(ids[0]), 'synthetic-secret-one');
    expect(await text.readSecret(ids[1]), 'synthetic-secret-two');
    expect(await text.readSecret('missing-slot'), isNull);
  });

  test('DraftEndpointKeyBinding scopes explicit keys to matching origin', () {
    EndpointValidationDto endpoint(String url, {bool isValid = true}) =>
        EndpointValidationDto(
          isValid: isValid,
          normalizedBaseUrl: url,
          modelsEndpoint: '$url/models',
          chatEndpoint: '$url/chat/completions',
          isLoopback: false,
          errorMessage: isValid ? '' : 'invalid',
        );

    final binding = DraftEndpointKeyBinding();
    final target = endpoint('https://api.freetheai.org/v1');
    final sameOriginDefaultPort = endpoint('https://API.FREETHEAI.ORG:443');
    final otherHost = endpoint('https://api.openai.com/v1');
    final otherPort = endpoint('https://api.freetheai.org:8443/v1');
    final otherScheme = endpoint('http://api.freetheai.org/v1');
    final invalid = endpoint('', isValid: false);

    binding.authorize('slot-a', target);
    expect(binding.authorizedSlotFor(target), 'slot-a');
    expect(binding.authorizedSlotFor(sameOriginDefaultPort), 'slot-a');
    expect(binding.authorizedSlotFor(otherHost), isNull);
    expect(binding.authorizedSlotFor(otherPort), isNull);
    expect(binding.authorizedSlotFor(otherScheme), isNull);

    // Invalid endpoint does not authorize a key for later URLs.
    binding.authorize('slot-b', invalid);
    expect(binding.authorizedSlotFor(target), isNull);

    // Retaining across same-origin edits keeps slot; changing origin clears it.
    binding.authorize('slot-c', target);
    binding.retainIfSameOrigin(sameOriginDefaultPort);
    expect(binding.authorizedSlotFor(target), 'slot-c');
    binding.retainIfSameOrigin(otherHost);
    expect(binding.authorizedSlotFor(target), isNull);

    // Explicit null selection clears authorization.
    binding.authorize('slot-d', target);
    binding.authorize(null, target);
    expect(binding.authorizedSlotFor(target), isNull);
  });

  testWidgets('LunaModelKeyIsland reports saved and selected key slots', (
    tester,
  ) async {
    disk['text'] = {
      'version': 3,
      'value': jsonEncode({
        'keys': ['ftai_fixture_old1111'],
        'ids': ['slot-existing'],
        'active': 0,
        'legacy': 'slot-existing',
      }),
    };
    final controller = TextEditingController();
    addTearDown(controller.dispose);
    final selectedSlots = <String?>[];
    final cardId = LunaRustBridge.activeCharacterCard.id;

    await tester.pumpWidget(
      MaterialApp(
        theme: buildLunaTheme(),
        home: Scaffold(
          body: LunaModelKeyIsland(
            scope: LunaModelKeyScope.text,
            cardId: cardId,
            controller: controller,
            fieldKey: const Key('synthetic-text-key-field'),
            onKeySelected: selectedSlots.add,
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(LunaModelKeyIsland.toggleKey));
    await tester.pumpAndSettle();

    // Selecting an existing key notifies the parent with its slot ID.
    await tester.tap(find.text('fta••••••1111').last);
    await tester.pumpAndSettle();
    expect(selectedSlots, ['slot-existing']);
    expect(
      await LunaRustBridge.resolveModelKeyOverride(
        LunaModelKeyScope.text,
        cardId,
        'slot-existing',
      ),
      'ftai_fixture_old1111',
    );

    // Saving a new key notifies the parent with the new slot ID.
    await tester.tap(find.byKey(LunaModelKeyIsland.toggleKey));
    await tester.pumpAndSettle();
    await tester.enterText(
      find.byKey(const Key('synthetic-text-key-field')),
      'ftai_fixture_new2222',
    );
    await tester.pump();
    await tester.tap(find.byKey(LunaModelKeyIsland.saveKey));
    await tester.pumpAndSettle();

    expect(selectedSlots, hasLength(2));
    final newSlot = selectedSlots.last!;
    expect(newSlot, isNot('slot-existing'));
    expect(
      await LunaRustBridge.resolveModelKeyOverride(
        LunaModelKeyScope.text,
        cardId,
        newSlot,
      ),
      'ftai_fixture_new2222',
    );
    // The old slot is no longer bound to this card, so override lookup returns null.
    expect(
      await LunaRustBridge.resolveModelKeyOverride(
        LunaModelKeyScope.text,
        cardId,
        'slot-existing',
      ),
      isNull,
    );
  });
}
