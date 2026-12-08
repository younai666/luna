import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_chat_storage.dart';

import 'support/private_chat_fixture.dart';

Future<void> testExecutable(FutureOr<void> Function() testMain) async {
  setUp(() {
    LunaChatStorage.openPrivateChatForTest = (path) async =>
        privateChatFixture(path);
  });
  tearDown(resetPrivateChatFixtures);
  await testMain();
}
