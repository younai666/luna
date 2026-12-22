import 'dart:convert';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:luna/services/luna_secure_vault.dart';

enum LunaModelKeyScope { text, image }

@immutable
class LunaModelKeySelection {
  const LunaModelKeySelection(this.slotIds, this.previews, this.activeIndex);

  final List<String> slotIds;
  final List<String> previews;
  final int? activeIndex;
}

/// The shared encrypted pool for one credential type. A card persists only
/// its opaque slot ID in Rust. Reordering or deleting pool entries cannot
/// silently move a card to a different credential.
class LunaModelKeyStore extends ChangeNotifier {
  LunaModelKeyStore(this.scope, {required this.onPoolChanged});

  final LunaModelKeyScope scope;
  final void Function(List<String> ids, List<String> keys, String? legacySlot)
  onPoolChanged;
  ({List<String> ids, List<String> previews, String? legacySlot})? _pool;
  Future<void>? _loading;
  bool get _isImage => scope == LunaModelKeyScope.image;
  bool get isLoaded => _pool != null;

  String? get legacySlot => _pool?.legacySlot;

  LunaModelKeySelection? selectionFor(String? slot) {
    final pool = _pool;
    if (pool == null) return null;
    final index = slot == null ? -1 : pool.ids.indexOf(slot);
    return LunaModelKeySelection(
      pool.ids,
      pool.previews,
      index < 0 ? null : index,
    );
  }

  Future<void> load() async {
    if (_pool != null) return;
    await (_loading ??= _load().whenComplete(() => _loading = null));
  }

  Future<void> _load() async => _publish(await _read());

  Future<_KeySet> _read() async {
    final stored = await LunaSecureVault.loadApiKeySet(image: _isImage);
    return switch (stored?.version) {
      null => _KeySet([], [], null),
      1 => _KeySet(['legacy-0'], [stored!.value], 'legacy-0'),
      2 || 3 => _decode(stored!.value),
      _ => throw const FormatException('Unsupported API key set version.'),
    };
  }

  /// The bridge serializes mutations with character creation and deletion.
  Future<String> add(String secret) async {
    final key = secret.trim();
    if (key.isEmpty || utf8.encode(key).length > 4096) {
      throw ArgumentError('Invalid API key length.');
    }
    final pool = await _read();
    final existing = pool.keys.indexOf(key);
    if (existing >= 0) return pool.ids[existing];
    final random = Random.secure();
    final id = List.generate(
      16,
      (_) => random.nextInt(256),
    ).map((byte) => byte.toRadixString(16).padLeft(2, '0')).join();
    await _save(
      _KeySet([...pool.ids, id], [...pool.keys, key], pool.legacySlot),
    );
    return id;
  }

  Future<void> remove(String slot) async {
    final pool = await _read();
    final index = pool.ids.indexOf(slot);
    if (index < 0) return;
    await _save(
      _KeySet(
        [...pool.ids]..removeAt(index),
        [...pool.keys]..removeAt(index),
        pool.legacySlot == slot ? null : pool.legacySlot,
      ),
    );
  }

  Future<String?> readSecret(String slot) async {
    final pool = await _read();
    final index = pool.ids.indexOf(slot);
    return index < 0 ? null : pool.keys[index];
  }

  void bindingChanged() => notifyListeners();

  _KeySet _decode(String payload) {
    try {
      final data = jsonDecode(payload) as Map;
      final keys = (data['keys'] as List).cast<String>().toList();
      if (keys.any((key) => key.isEmpty)) {
        throw const FormatException();
      }
      if (!data.containsKey('ids')) {
        final ids = List.generate(keys.length, (index) => 'legacy-$index');
        final active = data['active'] as int?;
        if (active == null && keys.isNotEmpty && !_isImage) {
          throw const FormatException();
        }
        return _KeySet(ids, keys, active == null ? null : ids[active]);
      }
      final ids = (data['ids'] as List).cast<String>().toList();
      final legacy = data['legacy'] as String?;
      if (ids.length == keys.length &&
          ids.toSet().length == ids.length &&
          ids.every((id) => id.isNotEmpty) &&
          (legacy == null || ids.contains(legacy))) {
        return _KeySet(ids, keys, legacy);
      }
    } on FormatException {
      // A JSON parser error may include the original payload.
    } on TypeError {
      // Invalid entries are reported without the payload.
    } on RangeError {
      // Invalid legacy selection.
    }
    throw const FormatException('Invalid API key set.');
  }

  Future<void> _save(_KeySet pool) async {
    final legacy = pool.ids.indexOf(pool.legacySlot ?? '');
    await LunaSecureVault.saveApiKeySet(
      image: _isImage,
      payload: jsonEncode({
        'keys': pool.keys,
        'active': legacy >= 0
            ? legacy
            : (_isImage || pool.keys.isEmpty ? null : 0),
        'ids': pool.ids,
        'legacy': pool.legacySlot,
      }),
    );
    _publish(pool);
  }

  void _publish(_KeySet pool) {
    _pool = (
      ids: List.unmodifiable(pool.ids),
      previews: List.unmodifiable(pool.keys.map(mask)),
      legacySlot: pool.legacySlot,
    );
    onPoolChanged(pool.ids, pool.keys, pool.legacySlot);
    notifyListeners();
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
  const _KeySet(this.ids, this.keys, this.legacySlot);

  final List<String> ids;
  final List<String> keys;
  final String? legacySlot;
}
