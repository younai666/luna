part of 'luna_chat_storage.dart';

const _historyVersion = 2;
const _messagesPerBlock = 64;
const _recalledKey = 'recalledByBlock';
const _deferredKey = 'deferredByBlock';
const _unfinishedAiKey = 'unfinishedAiByBlock';
const _legacyIndex = _HistoryIndex('', {});
final _historyDecoder = utf8.decoder.fuse(json.decoder);
final _blockName = RegExp(r'^[0-9]+_[0-9]+_[0-9]+\.json$');

typedef _BlockRef = ({
  String name,
  int count,
  int integrity,
  List<int> unfinishedAi,
  List<int>? deferred,
  List<int> recalled,
});

bool _storedAi(Map<Object?, Object?> message) =>
    (message['sender'] as String?)?.toLowerCase() == 'ai';

String? _storedReplyTurnId(Object? value) =>
    value is String && value.isNotEmpty ? value : null;

String? _storedGroupId(Object? value) =>
    value is String && value.isNotEmpty ? value : null;

class _HistoryIndex {
  const _HistoryIndex(this.token, this.blocks);

  final String token;
  final Map<String, List<_BlockRef>> blocks;

  Iterable<String> get names =>
      blocks.values.expand((parts) => parts.map((part) => part.name));
}

class _CommittedHistory {
  const _CommittedHistory(this.index, this.snapshot);

  final _HistoryIndex index;
  final LunaChatHistorySnapshot snapshot;
}

class _HistoryWrite {
  const _HistoryWrite(this.root, this.index, this.metadata, this.changed);

  final String root;
  final _HistoryIndex index;
  final Map<String, Object?> metadata;
  final Map<String, List<LunaChatMessage>> changed;
}

String _joinHistoryPath(String directory, String name) =>
    '$directory${Platform.pathSeparator}$name';

Directory _blocksDir(File manifest) =>
    Directory(_joinHistoryPath(manifest.parent.path, 'chat_history_parts'));

File _blockFile(Directory parts, String name) =>
    File(_joinHistoryPath(parts.path, name));

Map<String, dynamic>? _readManifest(File file) {
  final Uint8List bytes;
  try {
    bytes = file.readAsBytesSync();
  } on PathNotFoundException {
    return null;
  }
  final decoded = _historyDecoder.convert(bytes);
  if (decoded is! Map<String, dynamic> || decoded['version'] is! int) {
    throw const FormatException('Invalid chat history structure.');
  }
  if (decoded['version'] != 1 && decoded['version'] != _historyVersion) {
    throw UnsupportedError('Unsupported chat history version.');
  }
  return decoded;
}

_HistoryIndex _decodeIndex(Map<String, dynamic> map) {
  if (map['version'] == 1) return _legacyIndex;
  if (map case {'token': final String token, 'blocks': final Map blocks}) {
    final unfinishedByBlock = switch (map[_unfinishedAiKey]) {
      null => null,
      final Map index => index,
      _ => throw const FormatException('Invalid unfinished AI message index.'),
    };
    final recalledByBlock = map[_recalledKey] as Map?;
    final deferredByBlock = map[_deferredKey] as Map?;
    final parsed = <String, List<_BlockRef>>{};
    for (final MapEntry(:key, :value) in blocks.entries) {
      if (key is! String || value is! List) {
        throw const FormatException('Invalid chat history blocks.');
      }
      final refs = <_BlockRef>[];
      for (final (position, entry) in value.indexed) {
        if (entry case [final String name, final int count, final int check]
            when _blockName.hasMatch(name) &&
                count > 0 &&
                count <= _messagesPerBlock &&
                (count == _messagesPerBlock || position == value.length - 1)) {
          refs.add((
            name: name,
            count: count,
            integrity: check,
            recalled: _decodeOffsets(recalledByBlock?[name], count),
            unfinishedAi: _decodeOffsets(unfinishedByBlock?[name], count),
            deferred: deferredByBlock == null
                ? null
                : _decodeOffsets(deferredByBlock[name], count),
          ));
        } else {
          throw const FormatException('Invalid chat history block.');
        }
      }
      parsed[key] = refs;
    }
    return _HistoryIndex(token, parsed);
  }
  throw const FormatException('Invalid chat history manifest.');
}

List<int> _decodeOffsets(Object? value, int count) {
  if (value == null) return const [];
  if (value is! List) {
    throw const FormatException('Invalid message offsets.');
  }
  final offsets = <int>[];
  var previous = -1;
  for (final offset in value) {
    if (offset is! int || offset <= previous || offset >= count) {
      throw const FormatException('Invalid message offset.');
    }
    offsets.add(offset);
    previous = offset;
  }
  return offsets;
}

List<Object?> _decodeBlockEntries(Uint8List bytes) {
  assert(() {
    LunaChatStorage.decodedMessageBlocksForTest++;
    return true;
  }());
  return _historyDecoder.convert(bytes) as List<Object?>;
}

_CommittedHistory? _readHistoryFile(File file) {
  final map = _readManifest(file);
  if (map == null) return null;
  if (map['conversations'] is! List) {
    throw const FormatException('Invalid chat history structure.');
  }
  try {
    final index = _decodeIndex(map);
    if (map['version'] == 1) {
      if (map['messagesByConversation'] is! Map) {
        throw const FormatException('Invalid legacy chat history structure.');
      }
      return _CommittedHistory(index, LunaChatStorage._decodeSnapshot(map));
    }

    final directory = _blocksDir(file);
    final recoverOffsets =
        map[_unfinishedAiKey] == null || map[_recalledKey] == null;
    final messages = <String, List<LunaChatMessage>>{};
    final groupConversationIds = {
      for (final row in map['conversations'] as List)
        if (row case {'id': final String id, 'groupId': final Object groupId}
            when _storedGroupId(groupId) != null)
          id.trim(),
    };
    final validatedIds = map['uniqueMessageIds'] == true;
    var maxSequence = (map['messageSeq'] as num?)?.toInt() ?? 0;
    for (final MapEntry(:key, :value) in index.blocks.entries) {
      final isGroup = groupConversationIds.contains(key);
      final blocks = <Uint8List?>[];
      final ids = <String>{};
      var duplicate = false;
      for (final (position, entry) in value.indexed) {
        final bytes = _readBlock(directory, entry);
        blocks.add(bytes);
        // Earlier v2 manifests lack these offsets. Recover them here in the
        // reader isolate and let the next manifest commit persist them.
        final recover =
            recoverOffsets ||
            (entry.deferred == null && entry.unfinishedAi.isNotEmpty);
        if (!validatedIds || recover) {
          final rows = _decodeBlockEntries(bytes).cast<Map<Object?, Object?>>();
          if (!validatedIds) {
            for (final row in rows) {
              final id = row['id'] as String;
              if (!ids.add(id)) duplicate = true;
              if (!isGroup) {
                maxSequence = max(
                  maxSequence,
                  LunaChatStorage.messageSequence(id) ?? 0,
                );
              }
            }
          }
          if (!recover) continue;
          value[position] = (
            name: entry.name,
            count: entry.count,
            integrity: entry.integrity,
            unfinishedAi: [
              for (final (i, row) in rows.indexed)
                if (_storedAi(row) &&
                    _storedReplyTurnId(row['replyTurnId']) != null)
                  i,
            ],
            deferred: [
              for (final (i, row) in rows.indexed)
                if (_storedAi(row) &&
                    row['replyDeferred'] == true &&
                    _storedReplyTurnId(row['replyTurnId']) != null)
                  i,
            ],
            recalled: [
              for (final (i, row) in rows.indexed)
                if (row['recall'] != null &&
                    LunaChatStorage._decodeMessage(
                      row,
                      () => null,
                      isGroup: isGroup,
                    )!.isRecalled)
                  i,
            ],
          );
        }
      }
      messages[key] = _StoredMessages(
        blocks,
        value,
        uniqueIds: !duplicate,
        isGroup: isGroup,
      );
    }
    map['messageSeq'] = maxSequence;
    return _CommittedHistory(
      index,
      LunaChatStorage._decodeSnapshot(map, blocks: messages),
    );
  } on TypeError {
    throw const FormatException('Invalid chat history fields.');
  }
}

Uint8List _readBlock(Directory directory, _BlockRef entry) {
  final Uint8List bytes;
  try {
    bytes = _blockFile(directory, entry.name).readAsBytesSync();
  } on PathNotFoundException {
    throw const FormatException('Missing chat history block.');
  }
  if (_integrity(bytes) != entry.integrity) {
    throw const FormatException('Unreadable chat history block.');
  }
  return bytes;
}

// Check immutable block contents before publishing the lazy lists, so a
// damaged block takes the same recovery path as a damaged legacy snapshot.
int _integrity(List<int> bytes) {
  var hash = 0x811c9dc5;
  for (final byte in bytes) {
    hash = ((hash ^ byte) * 0x01000193) & 0xffffffff;
  }
  return hash;
}

_CommittedHistory? _readHistory(String root) {
  final primary = LunaChatStorage._historyFile(root);
  final backup = File('${primary.path}.bak');
  var damaged = false;
  try {
    final loaded = _readHistoryFile(primary);
    if (loaded != null) return loaded;
  } on FormatException {
    damaged = true;
  }
  final restored = _readHistoryFile(backup);
  if (restored == null) {
    if (damaged) throw const FormatException('Unreadable chat history.');
    return null;
  }
  if (damaged) {
    primary.renameSync(
      '${primary.path}.corrupt-${DateTime.now().microsecondsSinceEpoch}',
    );
  }
  backup.renameSync(primary.path);
  return restored;
}

class _StoredMessages extends ListBase<LunaChatMessage> {
  _StoredMessages(
    this._raw,
    List<_BlockRef> refs, {
    required this.uniqueIds,
    required this.isGroup,
  }) : length = refs.isEmpty
           ? 0
           : (refs.length - 1) * _messagesPerBlock + refs.last.count,
       _decoded = List.filled(_raw.length, null),
       _deferred = [
         for (final (block, ref) in refs.indexed)
           for (final i in ref.deferred ?? const <int>[])
             block * _messagesPerBlock + i,
       ],
       _recalled = [
         for (final (block, ref) in refs.indexed)
           for (final i in ref.recalled) block * _messagesPerBlock + i,
       ],
       _unfinishedAi = [
         for (final (block, ref) in refs.indexed)
           for (final offset in ref.unfinishedAi)
             block * _messagesPerBlock + offset,
       ];

  final List<Uint8List?> _raw;
  final List<List<LunaChatMessage>?> _decoded;
  final List<int> _unfinishedAi;
  final List<int> _recalled;
  final List<int> _deferred;
  final bool uniqueIds;
  final bool isGroup;

  @override
  final int length;

  List<LunaChatMessage> _decode(int block) {
    final first = block * _messagesPerBlock;
    final entries = _decodeBlockEntries(_raw[block]!);
    final messages = <LunaChatMessage>[];
    for (final entry in entries) {
      messages.add(
        LunaChatStorage._decodeMessage(
          entry,
          () => messages.lastOrNull ?? (first == 0 ? null : this[first - 1]),
          isGroup: isGroup,
        )!,
      );
    }
    _raw[block] = null;
    return messages;
  }

  @override
  LunaChatMessage operator [](int index) {
    RangeError.checkValidIndex(index, this);
    final block = index ~/ _messagesPerBlock;
    final messages = _decoded[block] ??= _decode(block);
    return messages[index % _messagesPerBlock];
  }

  @override
  set length(int value) => throw UnsupportedError('Read-only chat history.');

  @override
  void operator []=(int index, LunaChatMessage value) =>
      throw UnsupportedError('Read-only chat history.');
}

class _MemoryHistoryMessages extends ListBase<LunaChatMessage> {
  _MemoryHistoryMessages(this._source);

  final _StoredMessages _source;
  Iterable<int> recalledBefore(int count) sync* {
    var skipped = 0;
    final unfinished = _source._unfinishedAi;
    for (final row in _source._recalled) {
      while (skipped < unfinished.length && unfinished[skipped] < row) {
        skipped++;
      }
      if (row - skipped >= count) break;
      if (skipped == unfinished.length || unfinished[skipped] != row) {
        yield row - skipped;
      }
    }
  }

  int _readBlock = -1;
  late List<Object?> _entries;

  @override
  int get length => _source.length - _source._unfinishedAi.length;

  @override
  LunaChatMessage operator [](int index) {
    RangeError.checkValidIndex(index, this);
    final unfinished = _source._unfinishedAi;
    // Search the count of skipped rows at or before this completed position.
    var low = 0;
    var high = unfinished.length;
    while (low < high) {
      final mid = (low + high) ~/ 2;
      if (unfinished[mid] - mid <= index) {
        low = mid + 1;
      } else {
        high = mid;
      }
    }
    final row = index + low;
    final block = row ~/ _messagesPerBlock;
    final offset = row % _messagesPerBlock;
    if (_source._decoded[block] case final decoded?) return decoded[offset];
    if (_readBlock != block) {
      _entries = _decodeBlockEntries(_source._raw[block]!);
      _readBlock = block;
    }
    // Index rows do not use the display reply group. Restoring that group
    // can walk back across several blocks in older chats.
    return LunaChatStorage._decodeMessage(_entries[offset], () => null)!;
  }

  @override
  set length(int value) => throw UnsupportedError('Read-only chat history.');

  @override
  void operator []=(int index, LunaChatMessage value) =>
      throw UnsupportedError('Read-only chat history.');
}

Map<String, Object?> _historyMetadata(LunaChatHistorySnapshot snapshot) => {
  'activeConversationId': snapshot.activeConversationId,
  'conversationSeq': snapshot.conversationSeq,
  'messageSeq': snapshot.messageSeq,
  if (snapshot.messageIdsNormalized) 'uniqueMessageIds': true,
  if (snapshot.sentComposerDrafts.isNotEmpty)
    'sentComposerDrafts': snapshot.sentComposerDrafts,
  'conversations': snapshot.conversations,
};

bool _sameMetadata(
  LunaChatHistorySnapshot first,
  LunaChatHistorySnapshot second,
) =>
    first.activeConversationId == second.activeConversationId &&
    first.conversationSeq == second.conversationSeq &&
    first.messageSeq == second.messageSeq &&
    first.messageIdsNormalized == second.messageIdsNormalized &&
    listEquals(first.conversations, second.conversations) &&
    mapEquals(first.sentComposerDrafts, second.sentComposerDrafts);

_HistoryWrite _planHistoryWrite(
  String root,
  LunaChatHistorySnapshot next,
  _CommittedHistory? current,
) {
  final token =
      '${DateTime.now().microsecondsSinceEpoch}_${_historyRandom.nextInt(1 << 32)}';
  final blocks = <String, List<_BlockRef>>{};
  final changed = <String, List<LunaChatMessage>>{};
  for (final MapEntry(:key, :value) in next.messagesByConversation.entries) {
    final oldBlocks = current?.index.blocks[key] ?? const [];
    final before = current?.snapshot.messagesByConversation[key];
    if (identical(before, value) && oldBlocks.isNotEmpty) {
      blocks[key] = oldBlocks;
      continue;
    }
    blocks[key] = [
      for (var start = 0; start < value.length; start += _messagesPerBlock)
        _planBlock(value, before, oldBlocks, start, token, changed),
    ];
  }
  return _HistoryWrite(
    root,
    _HistoryIndex(token, blocks),
    _historyMetadata(next),
    changed,
  );
}

bool _sameReferences(_HistoryIndex next, _HistoryIndex previous) {
  return next.blocks.length == previous.blocks.length &&
      next.blocks.entries.every(
        (entry) => listEquals(entry.value, previous.blocks[entry.key]),
      );
}

final _historyRandom = Random.secure();

_BlockRef _planBlock(
  List<LunaChatMessage> next,
  List<LunaChatMessage>? before,
  List<_BlockRef> oldBlocks,
  int start,
  String token,
  Map<String, List<LunaChatMessage>> changed,
) {
  final end = min(next.length, start + _messagesPerBlock);
  final position = start ~/ _messagesPerBlock;
  if (position < oldBlocks.length &&
      oldBlocks[position].count == end - start &&
      before != null &&
      _sameBlock(next, before, start, end)) {
    return oldBlocks[position];
  }
  final name = '${token}_${changed.length}.json';
  changed[name] = next.sublist(start, end);
  return (
    name: name,
    count: end - start,
    integrity: 0,
    unfinishedAi: const [],
    recalled: const [],
    deferred: const [],
  );
}

bool _sameBlock(
  List<LunaChatMessage> next,
  List<LunaChatMessage> before,
  int start,
  int end,
) {
  for (var at = start; at < end; at++) {
    if (!identical(next[at], before[at])) return false;
  }
  return true;
}

Future<_HistoryIndex> _commitHistoryInBackground(
  _HistoryWrite plan,
  bool discardBackup,
) => Isolate.run(
  () => _commitHistory(plan, discardBackup),
  debugName: 'Luna history writer',
);

_HistoryIndex _commitHistory(_HistoryWrite plan, bool discardBackup) {
  final target = LunaChatStorage._historyFile(plan.root);
  final temporary = File('${target.path}.tmp');
  final backup = File('${target.path}.bak');
  final stagedBackup = File('${backup.path}.tmp');
  final directory = _blocksDir(target);

  Iterable<String> names(File file) {
    final manifest = _readManifest(file);
    return manifest == null ? const [] : _decodeIndex(manifest).names;
  }

  final previous = names(target).toSet();
  Set<String> retired;
  try {
    retired = names(backup).toSet();
  } on FormatException {
    // A malformed previous backup cannot tell us which files it owned.
    retired = {};
  }
  final written = <String, _BlockRef>{};
  final encoder = JsonUtf8Encoder(null, LunaChatStorage._encodeHistoryValue);
  final created = <File>[];
  var backupOwnsNewBlocks = false;
  try {
    directory.createSync(recursive: true);
    for (final MapEntry(:key, :value) in plan.changed.entries) {
      final bytes = encoder.convert(value);
      final file = _blockFile(directory, key);
      created.add(file);
      file.writeAsBytesSync(bytes, flush: true);
      written[key] = (
        name: key,
        count: value.length,
        integrity: _integrity(bytes),
        recalled: [
          for (final (i, m) in value.indexed)
            if (m.isRecalled) i,
        ],
        deferred: [
          for (final (i, message) in value.indexed)
            if (message.replyDeferred) i,
        ],
        unfinishedAi: [
          for (final (position, message) in value.indexed)
            // A pending user row is restored as failed without its turn ID.
            if (!message.isUser &&
                _storedReplyTurnId(message.replyTurnId) != null)
              position,
        ],
      );
    }
    final index = _HistoryIndex(plan.index.token, {
      for (final MapEntry(:key, :value) in plan.index.blocks.entries)
        key: [for (final entry in value) written[entry.name] ?? entry],
    });
    temporary.writeAsBytesSync(
      encoder.convert({
        'version': _historyVersion,
        'token': index.token,
        ...plan.metadata,
        _recalledKey: {
          for (final entries in index.blocks.values)
            for (final entry in entries)
              if (entry.recalled.isNotEmpty) entry.name: entry.recalled,
        },
        _deferredKey: {
          for (final entries in index.blocks.values)
            for (final entry in entries)
              if (entry.deferred case final offsets? when offsets.isNotEmpty)
                entry.name: offsets,
        },
        _unfinishedAiKey: {
          for (final entries in index.blocks.values)
            for (final entry in entries)
              if (entry.unfinishedAi.isNotEmpty) entry.name: entry.unfinishedAi,
        },
        'blocks': {
          for (final MapEntry(:key, :value) in index.blocks.entries)
            key: [
              for (final entry in value)
                [entry.name, entry.count, entry.integrity],
            ],
        },
      }),
      flush: true,
    );
    if (discardBackup || target.existsSync()) {
      // If a deletion reaches the primary, the backup is already safe to
      // recover. A crash between renames leaves either complete snapshot.
      (discardBackup ? temporary : target).copySync(stagedBackup.path);
      stagedBackup.renameSync(backup.path);
      backupOwnsNewBlocks = discardBackup;
    }
    temporary.renameSync(target.path);
    if (discardBackup) retired.addAll(previous);
    final kept = {...index.names, if (!discardBackup) ...previous};
    _discardObsolete([
      if (discardBackup) backup,
      for (final old in retired.difference(kept)) _blockFile(directory, old),
    ]);
    return index;
  } catch (_) {
    // Once the deletion-safe backup is staged it can own the new blocks even
    // if publishing the primary failed. Leave them for the next commit.
    _discardObsolete([
      temporary,
      stagedBackup,
      if (!backupOwnsNewBlocks) ...created,
    ]);
    rethrow;
  }
}

void _discardObsolete(Iterable<File> obsolete) {
  for (final file in obsolete) {
    try {
      file.deleteSync();
    } on PathNotFoundException {
      // Another committed catalog may already have retired the same block.
    } on FileSystemException {
      // An obsolete file is unreferenced; failing to reclaim it cannot undo a commit.
      LunaDiagnostics.record(LunaEvent.storageFailed);
    }
  }
}
