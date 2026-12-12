import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_model_keys.dart';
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
      'keys': [],
      'active': null,
      'ids': [],
      'legacy': null,
    });
  });
}
