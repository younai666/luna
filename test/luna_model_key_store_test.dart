import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_model_keys.dart';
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

  test(
    'legacy keys, ordered edits and independent selections survive reopen',
    () async {
      disk.addAll({
        'text': {'version': 1, 'value': 'sk-fixture-text1111'},
        'image': {'version': 1, 'value': 'sk-fixture-image2222'},
      });
      final changes = <String?>[];
      final text = LunaModelKeyStore(
        LunaModelKeyScope.text,
        onActiveKeyChanged: changes.add,
      );
      final image = LunaModelKeyStore(
        LunaModelKeyScope.image,
        onActiveKeyChanged: (_) {},
      );
      expect(await text.loadActiveKey(), 'sk-fixture-text1111');
      expect(await image.loadActiveKey(), 'sk-fixture-image2222');
      expect(writes, 0);

      await Future.wait([text.add('sk-fixture-text3333'), text.select(0)]);
      expect(changes, ['sk-fixture-text3333', 'sk-fixture-text1111']);
      expect(text.selection.value!.previews, [
        'sk-f••••••1111',
        'sk-f••••••3333',
      ]);
      await image.select(null);
      expect(await image.loadActiveKey(), isNull);
      expect(await text.loadActiveKey(), 'sk-fixture-text1111');
      expect(disk['image']?['version'], 3);

      final reopened = LunaModelKeyStore(
        LunaModelKeyScope.image,
        onActiveKeyChanged: changes.add,
      );
      expect(await reopened.loadActiveKey(), isNull);
      expect(reopened.selection.value!.previews, ['sk-f••••••2222']);
      await reopened.select(0);
      expect(changes.last, 'sk-fixture-image2222');
      await reopened.remove(0);
      expect(reopened.selection.value!.previews, isEmpty);
      expect(jsonDecode(disk['image']!['value']! as String), {
        'keys': [],
        'active': null,
      });
      final empty = LunaModelKeyStore(
        LunaModelKeyScope.image,
        onActiveKeyChanged: (_) {},
      );
      expect(await empty.loadActiveKey(), isNull);
      expect(empty.selection.value!.previews, isEmpty);
    },
  );

  test(
    'failed reads and writes never publish or overwrite a key set',
    () async {
      disk['text'] = {'version': 2, 'value': '{invalid fixture'};
      final changes = <String?>[];
      final text = LunaModelKeyStore(
        LunaModelKeyScope.text,
        onActiveKeyChanged: changes.add,
      );
      await expectLater(text.add('synthetic-new-key'), throwsFormatException);
      expect(text.selection.value, isNull);
      expect(writes, 0);

      disk['text'] = {'version': 1, 'value': 'synthetic-legacy-key'};
      expect(await text.loadActiveKey(), 'synthetic-legacy-key');
      failWrite = true;
      await expectLater(
        text.add('synthetic-new-key'),
        throwsA(isA<PlatformException>()),
      );
      expect(await text.loadActiveKey(), 'synthetic-legacy-key');
      expect(changes, isEmpty);
      failWrite = false;
      await text.add('synthetic-new-key');
      expect(changes, ['synthetic-new-key']);
      expect(text.selection.value!.previews, hasLength(2));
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
    await tester.tap(find.widgetWithText(TextButton, '删除'));
    await tester.pumpAndSettle();
    expect(deleteKey, findsNothing);
    expect(writes, 1);
    expect(jsonDecode(disk['image']!['value']! as String), {
      'keys': [],
      'active': null,
    });
  });
}
