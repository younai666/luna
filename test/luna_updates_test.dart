import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_updates.dart';
import 'package:luna/src/rust/api/app_update.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_update_island.dart';

class _UpdateCheckApi implements RustLibApi {
  _UpdateCheckApi(this.result);

  LunaUpdateCheck result;

  @override
  Future<LunaUpdateCheck> crateApiAppUpdateCheckLunaUpdate({
    required String installedVersion,
    required List<String> abis,
    required String cacheDir,
    required bool manual,
  }) async => result;

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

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

  testWidgets('auto update check silences current log while manual logs it', (
    tester,
  ) async {
    final api = _UpdateCheckApi(const LunaUpdateCheck());
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
    addTearDown(LunaDiagnostics.clear);
    messenger.setMockMethodCallHandler(channel, (call) async {
      if (call.method == 'appInfo') {
        return <String, Object?>{
          'version': '1.0.8',
          'abis': <String>['arm64-v8a'],
          'cacheDir': '.',
          'canUpgradeFromGithub': true,
        };
      }
      return null;
    });
    await tester.runAsync(LunaDiagnostics.clear);
    late BuildContext ctx;
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (context) {
            ctx = context;
            return const SizedBox.shrink();
          },
        ),
      ),
    );

    await checkAndShowLunaUpdate(ctx, manual: false);
    await tester.pump();
    expect(
      LunaDiagnostics.entries.value.where((e) => e.event == LunaEvent.current),
      isEmpty,
    );

    await checkAndShowLunaUpdate(ctx, manual: true);
    await tester.pumpAndSettle();
    expect(
      LunaDiagnostics.entries.value.where((e) => e.event == LunaEvent.current),
      hasLength(1),
    );
    expect(find.text('当前已是最新版本'), findsOneWidget);
    dismissLunaToast();
    await tester.pumpAndSettle();

    api.result = const LunaUpdateCheck(error: 'network');
    await checkAndShowLunaUpdate(ctx, manual: false);
    await tester.pump();
    expect(
      LunaDiagnostics.entries.value.where(
        (e) => e.event == LunaEvent.updateCheckFailed,
      ),
      hasLength(1),
    );
  });
}
