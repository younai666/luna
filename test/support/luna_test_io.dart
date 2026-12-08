import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';

import 'private_chat_fixture.dart';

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

Future<LunaChatHistorySnapshot?> readWidgetPrivateHistory(
  WidgetTester tester,
) async {
  LunaChatHistorySnapshot? history;
  var complete = false;
  unawaited(
    readPrivateHistory().then((value) {
      history = value;
      complete = true;
    }),
  );
  await pumpUntilIo(tester, () => complete);
  return history;
}

Future<void> waitForFileImages(WidgetTester tester) async {
  final elements = find.byType(Image).evaluate().toList();
  var complete = false;
  unawaited(
    Future.wait([
      for (final element in elements)
        if ((element.widget as Image).image case final image
            when image is FileImage ||
                image is ResizeImage && image.imageProvider is FileImage)
          precacheImage(image, element),
    ]).then((_) => complete = true),
  );
  await pumpUntilIo(tester, () => complete);
}

Future<LunaComposerDrafts> readDurableDrafts(WidgetTester tester) async {
  LunaComposerDrafts? restored;
  unawaited(
    readPrivateHistory().then((history) async {
      final drafts = LunaComposerDrafts();
      await drafts.restore(history);
      restored = drafts;
    }),
  );
  await pumpUntilIo(tester, () => restored != null);
  return restored!;
}
