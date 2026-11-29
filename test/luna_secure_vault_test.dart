import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_secure_vault.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const channel = MethodChannel('com.luna.luna/vault');
  final messenger =
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;

  tearDown(() => messenger.setMockMethodCallHandler(channel, null));

  test('keeps the MissingPlugin fallbacks for a headless host', () async {
    expect(await LunaSecureVault.getStorageDir(), isNull);
    expect(await LunaSecureVault.loadApiKeySet(image: false), isNull);
    expect(await LunaSecureVault.loadApiKeySet(image: true), isNull);
    await LunaSecureVault.saveApiKeySet(image: true, payload: '{}');
    final cache = await LunaSecureVault.clearPhotoCache();
    expect(cache.deletedCount, 0);
    expect(cache.freedBytes, 0);
    expect(
      await LunaSecureVault.persistBackgroundImage(
        sourcePath: '/picked.png',
        slot: 'chat',
      ),
      '/picked.png',
    );
    await LunaSecureVault.clearBackgroundImage('chat');
  });

  test('preserves native replies and separates the credential slots', () async {
    final secrets = <String, String>{};
    messenger.setMockMethodCallHandler(channel, (call) async {
      final args = call.arguments as Map<Object?, Object?>?;
      final slot = args?['slot'] as String? ?? 'text';
      switch (call.method) {
        case 'getStorageDir':
          return '/private/files';
        case 'saveApiKeySet':
          secrets[slot] = args!['secret'] as String;
          return true;
        case 'loadApiKeySet':
          final value = secrets[slot];
          return value == null ? {} : {'version': 3, 'value': value};
        case 'clearPhotoCache':
          return {'deletedCount': 2, 'freedBytes': 314};
      }
      throw MissingPluginException();
    });

    expect(await LunaSecureVault.getStorageDir(), '/private/files');
    expect(await LunaSecureVault.loadApiKeySet(image: false), isNull);
    await LunaSecureVault.saveApiKeySet(image: false, payload: 'text fixture');
    await LunaSecureVault.saveApiKeySet(image: true, payload: 'image fixture');
    expect(await LunaSecureVault.loadApiKeySet(image: false), (
      version: 3,
      value: 'text fixture',
    ));
    expect(await LunaSecureVault.loadApiKeySet(image: true), (
      version: 3,
      value: 'image fixture',
    ));
    final cache = await LunaSecureVault.clearPhotoCache();
    expect(cache.deletedCount, 2);
    expect(cache.freedBytes, 314);
  });

  test('preserves native decryption and storage error codes', () async {
    messenger.setMockMethodCallHandler(channel, (call) async {
      throw PlatformException(
        code: call.method == 'loadApiKeySet'
            ? 'VAULT_AUTH_FAILED'
            : 'STORAGE_FAILURE',
      );
    });
    Matcher failure(String code) => throwsA(
      isA<PlatformException>().having((error) => error.code, 'code', code),
    );
    await expectLater(
      LunaSecureVault.loadApiKeySet(image: true),
      failure('VAULT_AUTH_FAILED'),
    );
    await expectLater(
      LunaSecureVault.getStorageDir(),
      failure('STORAGE_FAILURE'),
    );
    await expectLater(
      LunaSecureVault.saveApiKeySet(image: false, payload: '{}'),
      failure('STORAGE_FAILURE'),
    );
    await expectLater(
      LunaSecureVault.clearPhotoCache(),
      failure('STORAGE_FAILURE'),
    );
    await expectLater(
      LunaSecureVault.persistBackgroundImage(
        sourcePath: '/picked.png',
        slot: 'chat',
      ),
      failure('STORAGE_FAILURE'),
    );
    await expectLater(
      LunaSecureVault.clearBackgroundImage('chat'),
      failure('STORAGE_FAILURE'),
    );
  });

  test('rejects invalid replies and unacknowledged mutations', () async {
    final invalid = throwsA(
      isA<PlatformException>().having(
        (error) => error.code,
        'code',
        'INVALID_VAULT_RESPONSE',
      ),
    );
    messenger.setMockMethodCallHandler(channel, (_) async => null);
    await expectLater(LunaSecureVault.loadApiKeySet(image: false), invalid);
    await expectLater(LunaSecureVault.getStorageDir(), invalid);
    messenger.setMockMethodCallHandler(channel, (_) async => {'version': 3});
    await expectLater(LunaSecureVault.loadApiKeySet(image: true), invalid);
    messenger.setMockMethodCallHandler(channel, (_) async => false);
    await expectLater(
      LunaSecureVault.saveApiKeySet(image: false, payload: '{}'),
      invalid,
    );
    await expectLater(LunaSecureVault.clearBackgroundImage('chat'), invalid);
  });
}
