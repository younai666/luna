import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/screens/luna_character_card_transfer.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_theme.dart';

class _InvalidCharacterCardApi extends Fake implements RustLibApi {
  @override
  Future<List<CharacterCardImportDto>>
  crateApiProviderConfigPreviewCharacterCardImport({required String path}) =>
      Future.error('角色卡 PNG 已损坏');
}

void main() {
  testWidgets(
    'an invalid character file shows the Rust error without a preview',
    (tester) async {
      final directory = Directory.systemTemp.createTempSync(
        'luna-character-test',
      );
      addTearDown(() => directory.deleteSync(recursive: true));
      final staged = File('${directory.path}/staged.import')..createSync();
      const media = MethodChannel('com.luna.luna/media');
      final messenger = tester.binding.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(media, (call) async {
        expect(call.method, 'pickCharacterCardFile');
        return staged.path;
      });
      addTearDown(() => messenger.setMockMethodCallHandler(media, null));
      addTearDown(LunaRustBridge.useMockMemoryApi(_InvalidCharacterCardApi()));

      late BuildContext context;
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: Scaffold(
            body: Builder(
              builder: (value) {
                context = value;
                return const SizedBox();
              },
            ),
          ),
        ),
      );
      await tester.runAsync(() => LunaCharacterCardTransfer.import(context));
      await tester.pumpAndSettle();

      expect(find.text('角色卡 PNG 已损坏'), findsOneWidget);
      expect(find.text('确认导入'), findsNothing);
      expect(staged.existsSync(), isFalse);
      await tester.pump(const Duration(seconds: 3));
      await tester.pumpAndSettle();
    },
  );
}
