part of 'luna_chat_storage.dart';

typedef LunaComposerDraft = ({
  int revision,
  String text,
  String? quoteId,
  List<LunaPickedPhoto> photos,
  List<LunaMentionRange> mentions,
});

/// Debounces draft edits. A private send acknowledges its draft revision in
/// the same SQLite transaction as its message.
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
  final _dirtyScopes = <String>{};
  bool _groupWritable = false;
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

  Future<void> restore(
    FutureOr<LunaChatHistorySnapshot?> history, {
    Future<bool> Function(String conversationId, String messageId)? hasQuote,
  }) async {
    _storageDir = null;
    final saved = await history;
    final dir = await LunaChatStorage._resolveStorageDir();
    _sent.addAll(saved?.sentComposerDrafts ?? const {});
    _revision = _sent.values.fold(0, max);
    if (dir == null) return;
    await LunaChatStorage._queueMediaOperation(() async {
      final privateDrafts = await LunaPrivateChatStorage._readComposerDrafts();
      for (final draft in privateDrafts) {
        await _restorePrivateDraft(dir, draft, saved, hasQuote);
      }
      final groups = await _readGroupManifest(dir);
      _groupWritable = groups != null;
      if (groups != null) await _restoreGroupDrafts(dir, groups);
    });
    _storageDir = dir;
  }

  Future<Map<String, dynamic>?> _readGroupManifest(String dir) async {
    try {
      final source = await _file(dir).readAsString();
      final decoded = jsonDecode(source);
      if (decoded is! Map<String, dynamic>) {
        throw const FormatException('Invalid group composer drafts.');
      }
      return decoded;
    } on PathNotFoundException {
      return const {};
    } on FileSystemException {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      return null;
    } on FormatException {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      return null;
    }
  }

  Future<LunaPickedPhoto?> _loadDraftPhoto(
    String dir,
    String file,
    String name,
  ) async {
    final path = LunaChatStorage._joinHistoryPath(_mediaDir(dir).path, file);
    return await _isFile(path) ? LunaPickedPhoto(path: path, name: name) : null;
  }

  Future<void> _restoreGroupDrafts(
    String dir,
    Map<String, dynamic> entries,
  ) async {
    for (final MapEntry(key: scope, :value) in entries.entries) {
      if (!scope.startsWith('group/') ||
          value is! Map ||
          value['revision'] is! int) {
        continue;
      }
      final revision = value['revision'] as int;
      _revision = max(revision, _revision);
      final text = value['text'] is String ? value['text'] as String : '';
      final quote = value['quoteId'] is String
          ? value['quoteId'] as String
          : null;
      final photos = <LunaPickedPhoto>[];
      if (value['photos'] case final List rows) {
        for (final row in rows) {
          if (row case {'file': final String file, 'name': final String name}
              when _ownedLeaf.hasMatch(file)) {
            if (await _loadDraftPhoto(dir, file, name) case final photo?) {
              photos.add(photo);
            }
          }
        }
        if (photos.length != rows.length) _dirtyScopes.add(scope);
      }
      if (text.isEmpty && quote == null && photos.isEmpty) continue;
      _entries[scope] = (
        revision: revision,
        text: text,
        quoteId: quote,
        photos: List.unmodifiable(photos),
        mentions: _readMentions(value['mentions'], text),
      );
    }
  }

  Future<void> _restorePrivateDraft(
    String dir,
    PrivateChatComposerDraftDto row,
    LunaChatHistorySnapshot? history,
    Future<bool> Function(String conversationId, String messageId)? hasQuote,
  ) async {
    final scope = row.scope;
    final revision = row.revision.toInt();
    _revision = max(revision, _revision);
    if (revision <= (_sent[scope] ?? 0)) {
      // The sent message can own these same files.
      _dirtyScopes.add(scope);
      return;
    }
    final photos = [
      for (final photo in row.photos)
        ?await _loadDraftPhoto(dir, photo.path, photo.name),
    ];
    final chatId = switch (scope.split('/')) {
      ['chat', final id] || ['merged', final id, _] => id,
      _ => null,
    };
    final conversations =
        history?.conversations ?? const <LunaConversationSummary>[];
    if (chatId != null && !conversations.any((chat) => chat.id == chatId)) {
      _retiredPhotos.addAll(photos);
      _dirtyScopes.add(scope);
      return;
    }
    final quoteChat =
        chatId ??
        conversations
            .where((chat) => roleScope(chat.characterCardId ?? '') == scope)
            .firstOrNull
            ?.id;
    String? quote;
    if (row.quoteId case final id? when quoteChat != null) {
      final valid = hasQuote != null
          ? await hasQuote(quoteChat, id)
          : (history?.messagesByConversation[quoteChat]?.any(
                  (message) =>
                      message.id == id &&
                      !message.isRecalled &&
                      !message.replyDeferred,
                ) ??
                false);
      if (valid) quote = id;
    }
    if (quote != row.quoteId || photos.length != row.photos.length) {
      _dirtyScopes.add(scope);
    }
    if (row.text.isEmpty && quote == null && photos.isEmpty) return;
    _entries[scope] = (
      revision: revision,
      text: row.text,
      quoteId: quote,
      photos: List.unmodifiable(photos),
      mentions: const [],
    );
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
        _dirtyScopes.add(scope);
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
    _dirtyScopes.add(scope);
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
      _dirtyScopes.add(scope);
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
      _dirtyScopes.add(key);
      return true;
    });
    _sent.remove(scope);
    return flush();
  }

  Future<void> forgetRole(String cardId) {
    final scope = roleScope(cardId);
    final draft = this[scope];
    if (draft != null) _retiredPhotos.addAll(draft.photos);
    if (_entries.remove(scope) != null) _dirtyScopes.add(scope);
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
    LunaChatHistorySnapshot original,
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
        await _writePrivateDrafts(dir, migrated, const []);
      }
    }
    if (!await LunaPrivateChatStorage.commitConversationMerge(
      original,
      merged.snapshot,
    )) {
      throw '无法合并旧版单聊记录';
    }
    _entries.addAll(migrated);
    for (final ids in sourcesByTarget.values) {
      for (final id in ids) {
        final scope = chatScope(id);
        final removed = _entries.remove(scope);
        _sent.remove(scope);
        if (removed != null) {
          _retiredPhotos.addAll(removed.photos);
          _dirtyScopes.add(scope);
        }
      }
    }
  });

  Future<void> flush() {
    _debounce?.cancel();
    _debounce = null;
    final dir = _storageDir;
    if (_dirtyScopes.isEmpty || dir == null) return _lastWrite;
    return _lastWrite = LunaChatStorage._queueMediaOperation(() async {
      if (_dirtyScopes.isEmpty) return;
      final dirty = Set.of(_dirtyScopes);
      _dirtyScopes.clear();
      final retired = Set.of(_retiredPhotos);
      final retainedPaths = {
        for (final draft in _entries.values)
          for (final photo in draft.photos) photo.path,
      };
      final private = dirty
          .where((scope) => !scope.startsWith('group/'))
          .toList();
      try {
        if (private.isNotEmpty) {
          await _writePrivateDrafts(
            dir,
            {for (final scope in private) scope: ?_entries[scope]},
            [
              for (final scope in private)
                if (!_entries.containsKey(scope)) scope,
            ],
          );
        }
        if (_groupWritable &&
            dirty.any((scope) => scope.startsWith('group/'))) {
          await _writeManifest(dir, _entries);
        }
        await _deleteOwnedPhotos(
          dir,
          retired.where((photo) => !retainedPaths.contains(photo.path)),
        );
        _retiredPhotos.removeAll(retired);
      } on String {
        _dirtyScopes.addAll(dirty);
        LunaDiagnostics.record(LunaEvent.storageFailed);
      } on FileSystemException {
        _dirtyScopes.addAll(dirty);
        LunaDiagnostics.record(LunaEvent.storageFailed);
      }
    });
  }

  static Future<void> _writePrivateDrafts(
    String dir,
    Map<String, LunaComposerDraft> entries,
    List<String> deleted,
  ) => LunaPrivateChatStorage._saveComposerDrafts([
    for (final MapEntry(key: scope, value: draft) in entries.entries)
      PrivateChatComposerDraftDto(
        scope: scope,
        revision: PlatformInt64Util.from(draft.revision),
        text: draft.text,
        quoteId: draft.quoteId,
        photos: [
          for (final photo in draft.photos)
            if (_ownedName(dir, photo) case final name?)
              PrivateChatPhotoDto(path: name, name: photo.name),
        ],
      ),
  ], deleted);

  static Future<void> _writeManifest(
    String dir,
    Map<String, LunaComposerDraft> entries,
  ) async {
    final file = _file(dir);
    final next = File('${file.path}.tmp');
    final bytes = JsonUtf8Encoder().convert({
      for (final MapEntry(key: scope, value: draft) in entries.entries)
        if (scope.startsWith('group/'))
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
