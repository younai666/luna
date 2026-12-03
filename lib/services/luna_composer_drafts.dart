part of 'luna_chat_storage.dart';

typedef LunaComposerDraft = ({
  int revision,
  String text,
  String? quoteId,
  List<LunaPickedPhoto> photos,
});

/// Autosave keeps typing off the history writer. History acknowledges a sent
/// revision in the same durable commit as its message.
class LunaComposerDrafts {
  static const _delay = Duration(milliseconds: 350);
  static final _ownedLeaf = RegExp(r'^\d+_\d+\.[a-z0-9]{1,10}$');
  static final _extension = RegExp(r'\.[a-zA-Z0-9]{1,10}$');
  static final _random = Random.secure();

  final _entries = <String, LunaComposerDraft>{};
  final _sent = <String, int>{};
  final _retiredPhotos = <LunaPickedPhoto>{};
  String? _storageDir;
  int _revision = 0;
  Timer? _debounce;
  bool _dirty = false;
  Future<void> _lastWrite = Future.value();

  static String chatScope(String id) => 'chat/$id';
  static String roleScope(String id) => 'role/$id';

  Map<String, int> get sentRevisions => Map.unmodifiable(_sent);

  LunaComposerDraft? operator [](String scope) {
    final draft = _entries[scope];
    return draft != null && draft.revision > (_sent[scope] ?? 0) ? draft : null;
  }

  Future<void> restore(FutureOr<LunaChatHistorySnapshot?> history) async {
    _storageDir = null;
    final reading = _readManifest();
    final saved = await history;
    final manifest = await reading;
    _sent.addAll(saved?.sentComposerDrafts ?? const {});
    _revision = _sent.values.fold(0, max);
    if (manifest == null) return;

    final (dir, entries) = manifest;
    try {
      if (entries.isNotEmpty) {
        await LunaChatStorage._queueMediaOperation(
          () => _reconcile(dir, entries, saved),
        );
      }
      _storageDir = dir;
    } catch (_) {
      _storageDir = null;
      LunaDiagnostics.record(LunaEvent.storageFailed);
    }
  }

  Future<(String, Map<String, dynamic>)?> _readManifest() async {
    try {
      final dir = await LunaChatStorage._resolveStorageDir();
      if (dir == null) return null;
      return await LunaChatStorage._queueMediaOperation(() async {
        final String source;
        try {
          source = await _file(dir).readAsString();
        } on PathNotFoundException {
          return (dir, const <String, dynamic>{});
        }
        final decoded = jsonDecode(source);
        if (decoded is! Map<String, dynamic>) {
          throw const FormatException('Invalid composer drafts.');
        }
        return (dir, decoded);
      });
    } catch (_) {
      // A failed read must never be followed by overwriting the original file.
      LunaDiagnostics.record(LunaEvent.storageFailed);
      return null;
    }
  }

  Future<void> _reconcile(
    String dir,
    Map<String, dynamic> entries,
    LunaChatHistorySnapshot? history,
  ) async {
    final chats = {for (final chat in history?.conversations ?? []) chat.id};
    final mediaPrefix = '${_mediaDir(dir).path}${Platform.pathSeparator}';
    final checkedDrafts = await Future.wait([
      for (final MapEntry(key: scope, :value) in entries.entries)
        if (value is Map &&
            value['revision'] is int &&
            (value['revision'] as int) > (_sent[scope] ?? 0) &&
            value['photos'] is List)
          Future.wait<LunaPickedPhoto?>([
            for (final photo in value['photos'] as List)
              if (photo
                  case {'file': final String leaf, 'name': final String name}
                  when _ownedLeaf.hasMatch(leaf))
                _isFile('$mediaPrefix$leaf').then(
                  (exists) => exists
                      ? LunaPickedPhoto(path: '$mediaPrefix$leaf', name: name)
                      : null,
                )
              else
                Future<LunaPickedPhoto?>.value(),
          ]).then((photos) => MapEntry(scope, photos)),
    ]);
    final photosByScope = Map.fromEntries(checkedDrafts);
    for (final MapEntry(key: scope, :value) in entries.entries) {
      if (value is! Map || value['revision'] is! int) continue;
      final revision = value['revision'] as int;
      _revision = max(revision, _revision);
      if (revision <= (_sent[scope] ?? 0)) {
        _dirty = true;
        continue;
      }
      final checkedPhotos = photosByScope[scope] ?? const [];
      final photos = checkedPhotos.whereType<LunaPickedPhoto>().toList();
      if (photos.length != checkedPhotos.length) _dirty = true;
      final chatId = scope.startsWith('chat/') ? scope.substring(5) : null;
      if (chatId != null && !chats.contains(chatId)) {
        _retiredPhotos.addAll(photos);
        _dirty = true;
        continue;
      }
      final text = value['text'] is String ? value['text'] as String : '';
      final savedQuote = value['quoteId'];
      final quote =
          savedQuote is String &&
              (history?.messagesByConversation[chatId]?.any(
                    (message) =>
                        message.id == savedQuote &&
                        !message.isRecalled &&
                        !message.replyDeferred,
                  ) ??
                  false)
          ? savedQuote
          : null;
      if (quote != savedQuote) _dirty = true;
      if (text.isEmpty && quote == null && photos.isEmpty) continue;
      _entries[scope] = (
        revision: revision,
        text: text,
        quoteId: quote,
        photos: List.unmodifiable(photos),
      );
    }
  }

  void update(
    String scope, {
    required String text,
    required String? quoteId,
    required List<LunaPickedPhoto> photos,
  }) {
    final old = this[scope];
    if (text.isEmpty && quoteId == null && photos.isEmpty) {
      if (old != null) {
        _entries.remove(scope);
        _retiredPhotos.addAll(old.photos);
        _dirty = true;
        unawaited(flush());
      }
      return;
    }
    if (old?.text == text &&
        old?.quoteId == quoteId &&
        listEquals(old?.photos, photos)) {
      return;
    }
    if (old != null) {
      _retiredPhotos.addAll(old.photos.where((p) => !photos.contains(p)));
    }
    _entries[scope] = (
      revision: old?.revision ?? ++_revision,
      text: text,
      quoteId: quoteId,
      photos: List.unmodifiable(photos),
    );
    _dirty = true;
    _debounce?.cancel();
    if (_storageDir != null) _debounce = Timer(_delay, flush);
  }

  int? markSent(String scope) {
    final draft = this[scope];
    if (draft != null) _sent[scope] = draft.revision;
    return draft?.revision;
  }

  Future<void> confirmSent(String scope, int revision) {
    // Keep a copy until history commits. A newer edit may already own the scope.
    if (_entries[scope]?.revision == revision) {
      _entries.remove(scope);
      _dirty = true;
    }
    return flush();
  }

  Future<void> forgetConversation(String id) {
    final scope = chatScope(id);
    final draft = this[scope];
    if (draft != null) _retiredPhotos.addAll(draft.photos);
    if (_entries.remove(scope) != null) _dirty = true;
    _sent.remove(scope);
    return flush();
  }

  Future<void> forgetRole(String cardId) {
    final scope = roleScope(cardId);
    final draft = this[scope];
    if (draft != null) _retiredPhotos.addAll(draft.photos);
    if (_entries.remove(scope) != null) _dirty = true;
    _sent.remove(scope);
    return flush();
  }

  /// Migrates unsent drafts from legacy merged conversations onto their new
  /// unified target conversation scope (preferring the newest legacy draft).
  Future<void> migrateMergedConversations(
    Map<String, List<String>> mergedSourceIdsByTarget,
  ) {
    if (mergedSourceIdsByTarget.isEmpty) return Future<void>.value();
    var touched = false;
    for (final MapEntry(key: targetId, value: sources)
        in mergedSourceIdsByTarget.entries) {
      final targetScope = chatScope(targetId);
      LunaComposerDraft? chosen;
      for (final oldId in sources.reversed) {
        final oldScope = chatScope(oldId);
        final draft = this[oldScope];
        if (draft != null && chosen == null) {
          chosen = draft;
        } else if (draft != null) {
          _retiredPhotos.addAll(draft.photos);
        }
        if (_entries.remove(oldScope) != null) touched = true;
        _sent.remove(oldScope);
      }
      if (chosen != null && this[targetScope] == null) {
        _entries[targetScope] = (
          revision: ++_revision,
          text: chosen.text,
          quoteId: chosen.quoteId,
          photos: chosen.photos,
        );
        touched = true;
      }
    }
    if (!touched) return Future<void>.value();
    _dirty = true;
    return flush();
  }

  Future<void> flush() {
    _debounce?.cancel();
    _debounce = null;
    final dir = _storageDir;
    if (!_dirty || dir == null) return _lastWrite;
    _dirty = false;
    final entries = Map.of(_entries);
    final retired = Set.of(_retiredPhotos);
    return _lastWrite = LunaChatStorage._queueMediaOperation(() async {
      try {
        final file = _file(dir);
        final next = File('${file.path}.tmp');
        await file.parent.create(recursive: true);
        await next.writeAsBytes(
          JsonUtf8Encoder().convert({
            for (final MapEntry(key: scope, value: draft) in entries.entries)
              scope: {
                'revision': draft.revision,
                'text': draft.text,
                if (draft.quoteId != null) 'quoteId': draft.quoteId,
                if (draft.photos.isNotEmpty)
                  'photos': [
                    for (final photo in draft.photos)
                      if (_ownedName(dir, photo) case final name?)
                        {'file': name, 'name': photo.name},
                  ],
              },
          }),
          flush: true,
        );
        await next.rename(file.path);
        await _deleteOwnedPhotos(dir, retired);
        _retiredPhotos.removeAll(retired);
      } catch (_) {
        _dirty = true;
        LunaDiagnostics.record(LunaEvent.storageFailed);
      }
    });
  }

  Future<LunaPickedPhoto> stagePhoto(LunaPickedPhoto photo) {
    final dir = _storageDir;
    if (dir == null) {
      return Future.error(StateError('Draft storage unavailable.'));
    }
    return LunaChatStorage._queueMediaOperation(() async {
      final folder = await _mediaDir(dir).create(recursive: true);
      final extension =
          _extension.firstMatch(photo.path)?.group(0)?.toLowerCase() ?? '.jpg';
      final id =
          '${DateTime.now().microsecondsSinceEpoch}_${_random.nextInt(1 << 32)}';
      final target = File(
        '${folder.path}${Platform.pathSeparator}$id$extension',
      );
      final staged = LunaPickedPhoto(path: target.path, name: photo.name);
      try {
        await File(photo.path).copy(staged.path);
        return staged;
      } catch (_) {
        await _deleteOwnedPhotos(dir, [staged]);
        rethrow;
      }
    });
  }

  Future<void> discardStagedPhoto(LunaPickedPhoto photo) {
    final dir = _storageDir;
    return dir == null
        ? Future.value()
        : LunaChatStorage._queueMediaOperation(
            () => _deleteOwnedPhotos(dir, [photo]),
          );
  }

  static File _file(String dir) => File(
    '$dir${Platform.pathSeparator}${LunaChatStorage._coreSubdir}${Platform.pathSeparator}composer_drafts.json',
  );

  // The @ keeps this namespace distinct from sanitized conversation IDs.
  // Accepted photos stay at the same path and are removed with their messages.
  static Directory _mediaDir(String dir) => Directory(
    '$dir${Platform.pathSeparator}${LunaChatStorage._mediaSubdir}${Platform.pathSeparator}@composer',
  );

  static String? _ownedName(String dir, LunaPickedPhoto photo) {
    final prefix = '${_mediaDir(dir).path}${Platform.pathSeparator}';
    if (!photo.path.startsWith(prefix)) return null;
    final leaf = photo.path.substring(prefix.length);
    return _ownedLeaf.hasMatch(leaf) ? leaf : null;
  }

  static Future<bool> _isFile(String path) async =>
      await FileSystemEntity.type(path, followLinks: false) ==
      FileSystemEntityType.file;

  static Future<void> _deleteOwnedPhotos(
    String dir,
    Iterable<LunaPickedPhoto> photos,
  ) async {
    for (final photo in photos) {
      if (_ownedName(dir, photo) == null) continue;
      try {
        if (await _isFile(photo.path)) await File(photo.path).delete();
      } on FileSystemException {
        LunaDiagnostics.record(LunaEvent.storageFailed);
      }
    }
  }
}
