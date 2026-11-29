import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:luna/services/luna_secure_vault.dart';

enum LunaModelKeyScope { text, image }

@immutable
class LunaModelKeySelection {
  const LunaModelKeySelection(this.previews, this.activeIndex);

  final List<String> previews;
  final int? activeIndex;
}

class LunaModelKeyStore {
  LunaModelKeyStore(this.scope, {required this.onActiveKeyChanged});

  final LunaModelKeyScope scope;
  final void Function(String?) onActiveKeyChanged;
  final _selection = ValueNotifier<LunaModelKeySelection?>(null);
  Future<void> _pending = Future<void>.value();

  ValueListenable<LunaModelKeySelection?> get selection => _selection;
  bool get _isImage => scope == LunaModelKeyScope.image;

  Future<String?> loadActiveKey() => _serialize(() async {
    final state = await _read();
    _publish(state);
    return state.activeKey;
  });

  Future<void> add(String secret) {
    final key = secret.trim();
    if (key.isEmpty || utf8.encode(key).length > 4096) {
      return Future<void>.error(ArgumentError('Invalid API key length.'));
    }
    return _edit((current) {
      final existing = current.keys.indexOf(key);
      if (existing == current.activeIndex) return current;
      if (existing >= 0) return _KeySet(current.keys, existing);
      return _KeySet([...current.keys, key], current.keys.length);
    });
  }

  Future<void> select(int? index) => _edit((current) {
    if (current.activeIndex == index) return current;
    if (index == null) {
      if (!_isImage) throw StateError('A text key must be selected.');
    } else {
      RangeError.checkValidIndex(index, current.keys);
    }
    return _KeySet(current.keys, index);
  });

  Future<void> remove(int index) => _edit((current) {
    RangeError.checkValidIndex(index, current.keys);
    final keys = [...current.keys]..removeAt(index);
    final active = current.activeIndex;
    final int? nextActive;
    if (keys.isEmpty || active == null) {
      nextActive = null;
    } else if (index == active) {
      nextActive = index.clamp(0, keys.length - 1);
    } else {
      nextActive = index < active ? active - 1 : active;
    }
    return _KeySet(keys, nextActive);
  });

  Future<_KeySet> _read() async {
    final stored = await LunaSecureVault.loadApiKeySet(image: _isImage);
    return switch (stored?.version) {
      null => const _KeySet([], null),
      1 => _KeySet([stored!.value], 0),
      2 || 3 => _decode(stored!.value),
      _ => throw const FormatException('Unsupported API key set version.'),
    };
  }

  _KeySet _decode(String payload) {
    try {
      final data = jsonDecode(payload);
      if (data is Map && data['keys'] is List) {
        final keys = (data['keys'] as List).cast<String>().toList();
        final active = data['active'];
        if (keys.every((key) => key.isNotEmpty) &&
            (active == null
                ? keys.isEmpty || _isImage
                : active is int && active >= 0 && active < keys.length)) {
          return _KeySet(keys, active as int?);
        }
      }
    } on FormatException {
      // A JSON parser error may include the original payload.
    } on TypeError {
      // Invalid array entries are also reported without the payload.
    }
    throw const FormatException('Invalid API key set.');
  }

  Future<void> _edit(_KeySet Function(_KeySet) change) => _serialize(() async {
    final current = await _read();
    if (_selection.value == null) _publish(current);
    final next = change(current);
    if (identical(current, next)) return;
    await LunaSecureVault.saveApiKeySet(
      image: _isImage,
      payload: jsonEncode({'keys': next.keys, 'active': next.activeIndex}),
    );
    if (current.activeKey != next.activeKey) {
      onActiveKeyChanged(next.activeKey);
    }
    _publish(next);
  });

  Future<T> _serialize<T>(Future<T> Function() run) {
    final operation = _pending.then((_) => run());
    _pending = operation.then<void>(
      (_) {},
      onError: (Object _, StackTrace _) {},
    );
    return operation;
  }

  void _publish(_KeySet state) {
    _selection.value = LunaModelKeySelection(
      List.unmodifiable(state.keys.map(mask)),
      state.activeIndex,
    );
  }

  static String mask(String key) {
    final chars = key.runes.toList(growable: false);
    if (chars.length <= 8) return '••••••••';
    final prefixLength = key.startsWith('sk-ant-')
        ? 7
        : key.startsWith('sk-') || key.startsWith('AIza')
        ? 4
        : 3;
    final end = prefixLength.clamp(0, chars.length - 5);
    final prefix = String.fromCharCodes(chars.take(end));
    final suffix = String.fromCharCodes(chars.skip(chars.length - 4));
    return '$prefix••••••$suffix';
  }
}

class _KeySet {
  const _KeySet(this.keys, this.activeIndex);

  final List<String> keys;
  final int? activeIndex;

  String? get activeKey => activeIndex == null ? null : keys[activeIndex!];
}
