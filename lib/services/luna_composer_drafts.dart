part of 'luna_chat_storage.dart';

typedef LunaComposerDraft = ({
  int revision,
  String text,
  String? quoteId,
  List<LunaPickedPhoto> photos,
  List<LunaMentionRange> mentions,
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
  static String groupScope(String id) => 'group/$id';
  static String _mergedDraftPrefix(String id) => 'merged/$id/';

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
      final chatId = switch (scope) {
        _ when scope.startsWith('chat/') => scope.substring(5),
        _ when scope.startsWith('merged/') => scope.split('/')[1],
        _ => null,
      };
      if (chatId != null && !chats.contains(chatId)) {
        _retiredPhotos.addAll(photos);
        _dirty = true;
        continue;
      }
      final text = value['text'] is String ? value['text'] as String : '';
      final savedQuote = value['quoteId'];
      final quoteChatId =
          chatId ??
          (scope.startsWith('role/')
              ? history?.conversations
                    .where(
                      (chat) =>
                          !chat.isGroup &&
                          chat.characterCardId == scope.substring(5),
                    )
                    .firstOrNull
                    ?.id
              : null);
      final isGroup = scope.startsWith('group/');
      final quote =
          savedQuote is String &&
              (isGroup ||
                  (history?.messagesByConversation[quoteChatId]?.any(
                        (message) =>
                            message.id == savedQuote &&
                            !message.isRecalled &&
                            !message.replyDeferred,
                      ) ??
                      false))
          ? savedQuote
          : null;
      if (quote != savedQuote) _dirty = true;
      if (text.isEmpty && quote == null && photos.isEmpty) continue;
      _entries[scope] = (
        revision: revision,
        text: text,
        quoteId: quote,
        photos: List.unmodifiable(photos),
        mentions: isGroup ? _readMentions(value['mentions'], text) : const [],
      );
    }
  }

  void update(
    String scope, {
    required String text,
    required String? quoteId,
    required List<LunaPickedPhoto> photos,
    List<LunaMentionRange>? mentions,
  }) {
    final old = this[scope];
    final ranges =
        mentions ?? (old?.text == text ? old?.mentions : null) ?? const [];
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
        listEquals(old?.photos, photos) &&
        listEquals(old?.mentions, ranges)) {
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
      mentions: List.unmodifiable(ranges),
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
    final prefix = _mergedDraftPrefix(id);
    _entries.removeWhere((key, draft) {
      if (key != scope && !key.startsWith(prefix)) return false;
      if (draft.revision > (_sent[key] ?? 0)) {
        _retiredPhotos.addAll(draft.photos);
      }
      _dirty = true;
      return true;
    });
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

  Future<void> forgetGroup(String groupId) {
    update(groupScope(groupId), text: '', quoteId: null, photos: const []);
    return flush();
  }

  /// Keep both draft scopes on disk until the merged history is committed.
  /// After an interruption, restore selects the scopes in the durable history.
  Future<void> commitConversationMerge(
    LunaChatMergeResult merged,
  ) => LunaChatStorage._queueMediaOperation(() async {
    final sourcesByTarget = merged.mergedSourceIdsByTarget;
    final migrated = <String, LunaComposerDraft>{};
    if (sourcesByTarget.isNotEmpty) {
      final dir =
          _storageDir ??
          (throw StateError('Cannot migrate unreadable composer drafts.'));
      for (final MapEntry(key: targetId, value: sources)
          in sourcesByTarget.entries) {
        final targetScope = chatScope(targetId);
        for (final sourceId in sources.reversed) {
          final draft = this[chatScope(sourceId)];
          if (draft == null) continue;
          final scope = migrated.containsKey(targetScope)
              ? '${_mergedDraftPrefix(targetId)}$sourceId'
              : targetScope;
          migrated[scope] = (
            revision: ++_revision,
            text: draft.text,
            quoteId:
                merged.remappedMessageIdsBySource[sourceId]?[draft.quoteId] ??
                draft.quoteId,
            photos: draft.photos,
            mentions: const [],
          );
        }
      }
      if (migrated.isNotEmpty) {
        await _writeManifest(dir, {..._entries, ...migrated});
      }
    }
    if (!await LunaChatStorage.save(merged.snapshot)) {
      throw FileSystemException('Cannot commit merged chat history.');
    }
    _entries.addAll(migrated);
    for (final ids in sourcesByTarget.values) {
      for (final id in ids) {
        final scope = chatScope(id);
        final removed = _entries.remove(scope);
        _sent.remove(scope);
        if (removed != null) {
          _retiredPhotos.addAll(removed.photos);
          _dirty = true;
        }
      }
    }
  });

  Future<void> flush() {
    _debounce?.cancel();
    _debounce = null;
    final dir = _storageDir;
    if (!_dirty || dir == null) return _lastWrite;
    return _lastWrite = LunaChatStorage._queueMediaOperation(() async {
      if (!_dirty) return;
      _dirty = false;
      final retired = Set.of(_retiredPhotos);
      final retainedPaths = {
        for (final draft in _entries.values)
          for (final photo in draft.photos) photo.path,
      };
      try {
        await _writeManifest(dir, _entries);
        await _deleteOwnedPhotos(
          dir,
          retired.where((photo) => !retainedPaths.contains(photo.path)),
        );
        _retiredPhotos.removeAll(retired);
      } catch (_) {
        _dirty = true;
        LunaDiagnostics.record(LunaEvent.storageFailed);
      }
    });
  }

  static Future<void> _writeManifest(
    String dir,
    Map<String, LunaComposerDraft> entries,
  ) async {
    final file = _file(dir);
    final next = File('${file.path}.tmp');
    final bytes = JsonUtf8Encoder().convert({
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
          if (draft.mentions.isNotEmpty)
            'mentions': [
              for (final mention in draft.mentions)
                {
                  'start': mention.start,
                  'end': mention.end,
                  'cardId': mention.cardId,
                },
            ],
        },
    });
    await file.parent.create(recursive: true);
    await next.writeAsBytes(bytes, flush: true);
    await next.rename(file.path);
  }

  static List<LunaMentionRange> _readMentions(Object? saved, String text) {
    if (saved is! List) return const [];
    final ranges = <LunaMentionRange>[];
    var previousEnd = 0;
    for (final value in saved) {
      if (value
          case {
            'start': final int start,
            'end': final int end,
            'cardId': final String? id,
          }
          when start >= previousEnd &&
              end > start + 2 &&
              end <= text.length &&
              text[start] == '@' &&
              text[end - 1] == ' ') {
        ranges.add((start: start, end: end, cardId: id));
        previousEnd = end;
      }
    }
    return List.unmodifiable(ranges);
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
