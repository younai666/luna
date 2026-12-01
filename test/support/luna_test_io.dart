import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';

Future<void> pumpUntilIo(WidgetTester tester, bool Function() ready) async {
  for (var i = 0; i < 200 && !ready(); i++) {
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 5)),
    );
    await tester.pump();
  }
  expect(ready(), isTrue, reason: 'Timed out waiting for local fixture I/O');
}

Future<void> waitForComposer(WidgetTester tester) {
  final composer = find.byType(LiquidGlassInputBar);
  return pumpUntilIo(
    tester,
    () =>
        composer.evaluate().isNotEmpty &&
        tester.widget<LiquidGlassInputBar>(composer).onSubmit != null,
  );
}

Future<LunaComposerDrafts> readDurableDrafts(WidgetTester tester) async {
  LunaComposerDrafts? restored;
  unawaited(
    LunaChatStorage.load().then((history) async {
      final drafts = LunaComposerDrafts();
      await drafts.restore(history);
      restored = drafts;
    }),
  );
  await pumpUntilIo(tester, () => restored != null);
  return restored!;
}
