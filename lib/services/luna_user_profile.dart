import 'package:flutter/foundation.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/group_chat.dart' as rust;

abstract final class LunaUserProfile {
  static final _nickname = ValueNotifier<String>('');
  static final _gender = ValueNotifier<String>('');
  static int _nicknameRevision = 0;
  static int _genderRevision = 0;
  static Future<void>? _genderWrites;

  static ValueListenable<String> get nickname => _nickname;
  static ValueListenable<String> get gender => _gender;

  static Future<void> load() async {
    final nicknameRevision = _nicknameRevision;
    final genderRevision = _genderRevision;
    await LunaRustBridge.ensureInitialized();
    if (LunaRustBridge.hasMemoryStorage) {
      final (nickname, gender) = await (
        rust.getUserNickname(),
        rust.getUserGender(),
      ).wait;
      if (nicknameRevision == _nicknameRevision) _nickname.value = nickname;
      if (genderRevision == _genderRevision) _gender.value = gender;
    }
  }

  static Future<void> save(String nickname) async {
    await LunaRustBridge.ensureInitialized();
    final saved = await rust.setUserNickname(nickname: nickname);
    _nicknameRevision++;
    _nickname.value = saved;
  }

  static Future<void> toggleGender(String gender) {
    final saved = (_genderWrites ?? Future<void>.value()).then((_) async {
      await LunaRustBridge.ensureInitialized();
      final next = _gender.value == gender ? '' : gender;
      final stored = await rust.setUserGender(gender: next);
      _genderRevision++;
      _gender.value = stored;
    });
    late final Future<void> tail;
    void release() {
      if (identical(_genderWrites, tail)) _genderWrites = null;
    }

    tail = saved.then<void>(
      (_) => release(),
      onError: (Object _, StackTrace _) => release(),
    );
    _genderWrites = tail;
    return saved;
  }
}
