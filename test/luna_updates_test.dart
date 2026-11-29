import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_updates.dart';
import 'package:luna/src/rust/api/app_update.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const channel = MethodChannel('com.luna.luna/update');
  final messenger =
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
  const release = LunaRelease(
    version: '1.0.0-beta.3',
    notes: '',
    apkName: 'Luna-1.0.0-beta.3-x86_64.apk',
    size: 32,
    digest: '',
  );

  tearDown(() => messenger.setMockMethodCallHandler(channel, null));

  test(
    'installer receives the selected release APK and reports the outcome',
    () async {
      const outcomes = {
        'opened': LunaInstallResult.opened,
        'permissionDenied': LunaInstallResult.permissionDenied,
        'missing': LunaInstallResult.missing,
        'incompatible': LunaInstallResult.incompatible,
      };
      for (final entry in outcomes.entries) {
        messenger.setMockMethodCallHandler(channel, (call) async {
          expect(call.method, 'installUpdate');
          expect(call.arguments, release.apkName);
          return entry.key;
        });
        expect(await LunaUpdates.install(release), entry.value);
      }
    },
  );

  test('an unavailable installer surfaces its platform error', () async {
    messenger.setMockMethodCallHandler(channel, (_) async {
      throw PlatformException(code: 'INSTALL');
    });
    await expectLater(
      LunaUpdates.install(release),
      throwsA(isA<PlatformException>()),
    );
  });
}
