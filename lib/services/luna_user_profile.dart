import 'package:flutter/foundation.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/group_chat.dart' as rust;

abstract final class LunaUserProfile {
  static final _nickname = ValueNotifier<String>('');
  static int _revision = 0;
  static ValueListenable<String> get nickname => _nickname;

  static Future<void> load() async {
    final revision = _revision;
    await LunaRustBridge.ensureInitialized();
    if (LunaRustBridge.hasMemoryStorage) {
      final stored = await rust.getUserNickname();
      if (revision == _revision) _nickname.value = stored;
    }
  }

  static Future<void> save(String nickname) async {
    await LunaRustBridge.ensureInitialized();
    final saved = await rust.setUserNickname(nickname: nickname);
    _revision++;
    _nickname.value = saved;
  }
}
