import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/painting.dart' show FileImage;
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show PlatformInt64Util;
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/stickers.dart' as rust;

typedef LunaStickerImportResult = ({
  int added,
  bool limitReached,
  bool unreadable,
});

/// The installation-wide catalogue owns its originals and first frames. A send
/// archives both in chat media before the catalogue can remove either source.
class LunaStickerLibrary {
  LunaStickerLibrary._(this.scope);

  static const limit = 200;
  static final user = LunaStickerLibrary._(rust.StickerLibraryScope.user);
  static final ai = LunaStickerLibrary._(rust.StickerLibraryScope.ai);
  static const _media = MethodChannel('com.luna.luna/media');
  final rust.StickerLibraryScope scope;
  final _items = ValueNotifier<List<rust.StickerDto>>(const []);
  Listenable get changes => _items;
  List<rust.StickerDto> get items => _items.value;
  Future<void> _operations = Future.value();

  Future<T> _serialize<T>(Future<T> Function() run) {
    final operation = _operations.then((_) => run());
    _operations = operation.then<void>(
      (_) {},
      onError: (Object _, StackTrace _) {},
    );
    return operation;
  }

  Future<void> load() => _serialize(_load);

  Future<void> _load() async {
    if (!Platform.isAndroid && !LunaRustBridge.hasMemoryStorage) {
      return;
    }
    await LunaRustBridge.ensureInitialized();
    if (!LunaRustBridge.hasMemoryStorage) {
      throw StateError('Sticker storage unavailable.');
    }
    await _refresh();
  }

  Future<void> _refresh() async {
    final next = await rust.listStickers(scope: scope);
    if (!listEquals(items, next)) _items.value = List.unmodifiable(next);
  }

  Future<LunaStickerImportResult> importFromGallery() =>
      _import('importStickers');

  static Future<LunaStickerImportResult> savePhoto(String path) =>
      user._import('savePhotoAsSticker', path: path);

  Future<LunaStickerImportResult> importShared(int id) =>
      _import('importSharedStickers', shareId: id);

  Future<LunaStickerImportResult> _import(
    String method, {
    String? path,
    int? shareId,
  }) => _serialize(() async {
    await _load();
    if (items.length >= limit) {
      return (added: 0, limitReached: true, unreadable: false);
    }
    final raw = await _media.invokeMapMethod<Object?, Object?>(method, {
      'scope': scope.name,
      'knownSha256': [for (final item in items) item.sha256],
      'remaining': limit - items.length,
      'path': ?path,
      'shareId': ?shareId,
    });
    if (raw == null) return (added: 0, limitReached: false, unreadable: false);
    final candidates = [
      for (final row in raw['items'] as List<Object?>)
        _readCandidate(row as Map<Object?, Object?>),
    ];
    final unreadable = raw['unreadable'] == true;
    if (candidates.isEmpty) {
      return (added: 0, limitReached: false, unreadable: unreadable);
    }

    final rust.StickerAddResultDto result;
    try {
      result = await rust.addStickers(scope: scope, stickers: candidates);
    } catch (_) {
      await _deleteFiles(candidates);
      rethrow;
    }
    try {
      if (result.addedIds.isNotEmpty) {
        if (scope == rust.StickerLibraryScope.ai) {
          await rust.scheduleAiStickerTagging();
        }
        await _refresh();
      }
    } finally {
      final added = result.addedIds.toSet();
      await _deleteFiles(
        candidates.where((item) => !added.contains(item.stickerId)),
      );
    }
    return (
      added: result.addedIds.length,
      limitReached: result.limitReached,
      unreadable: unreadable,
    );
  });

  static rust.StickerDto _readCandidate(Map<Object?, Object?> raw) =>
      rust.StickerDto(
        stickerId: raw['id'] as String,
        filePath: raw['path'] as String,
        thumbPath: raw['thumbPath'] as String,
        mimeType: raw['mimeType'] as String,
        isAnimated: raw['animated'] as bool,
        width: raw['width'] as int,
        height: raw['height'] as int,
        sha256: raw['sha256'] as String,
        sortOrder: 0,
        createdAtMs: PlatformInt64Util.from(0),
      );

  Future<void> moveToFront(Iterable<String> ids) => _serialize(() async {
    await rust.moveStickersToFront(stickerIds: ids.toList());
    await _refresh();
  });

  Future<void> delete(Iterable<String> ids) => _serialize(() async {
    final removed = await rust.deleteStickers(
      scope: scope,
      stickerIds: ids.toList(),
    );
    try {
      await _refresh();
    } finally {
      await _deleteFiles(removed);
    }
  });

  static Future<void> _deleteFiles(Iterable<rust.StickerDto> stickers) async {
    for (final sticker in stickers) {
      for (final path in [sticker.filePath, sticker.thumbPath]) {
        await FileImage(File(path)).evict();
        try {
          await File(path).delete();
        } on PathNotFoundException {
          // Deleting a file that is already gone is complete.
        }
      }
    }
  }

  Future<LunaStickerAttachment> archiveForChat(
    rust.StickerDto item,
    String conversationId,
  ) => _serialize(
    () => LunaChatStorage.persistConversationSticker(
      conversationId: conversationId,
      filePath: item.filePath,
      thumbPath: item.thumbPath,
      sha256: item.sha256,
      mimeType: item.mimeType,
      stickerId: item.stickerId,
      description: item.description,
      isAnimated: item.isAnimated,
      width: item.width,
      height: item.height,
    ),
  );

  /// Holds the catalogue source until SQLite has archived it in the group.
  Future<T> withMedia<T>(
    rust.StickerDto item,
    Future<T> Function(rust.StickerMediaDto media) use,
  ) => _serialize(
    () => use(
      rust.StickerMediaDto(
        stickerId: item.stickerId,
        filePath: item.filePath,
        thumbPath: item.thumbPath,
        mimeType: item.mimeType,
        isAnimated: item.isAnimated,
        width: item.width,
        height: item.height,
        sha256: item.sha256,
        description: item.description,
      ),
    ),
  );
}
