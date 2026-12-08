import 'dart:async';
import 'dart:collection';
import 'dart:convert';
import 'dart:io';
import 'dart:isolate';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart' show PlatformException;

import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/models/luna_group_mentions.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_directive_sanitizer.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_secure_vault.dart';
import 'package:luna/src/rust/api/reply_delivery.dart';

part 'luna_composer_drafts.dart';
part 'luna_chat_history_files.dart';

typedef LunaGroupListPreference = ({bool pinned, String? readThrough});

/// Immutable snapshot of all persisted Luna conversations, messages, reactions,
/// and media references.
@immutable
class LunaChatHistorySnapshot {
  const LunaChatHistorySnapshot({
    required this.conversations,
    required this.messagesByConversation,
    required this.activeConversationId,
    required this.conversationSeq,
    required this.messageSeq,
    this.messageIdsNormalized = false,
    this.sentComposerDrafts = const {},
  });

  final List<LunaConversationSummary> conversations;
  final Map<String, List<LunaChatMessage>> messagesByConversation;
  final String? activeConversationId;
  final int conversationSeq;
  final int messageSeq;
  final bool messageIdsNormalized;
  final Map<String, int> sentComposerDrafts;

  bool get isEmpty => conversations.isEmpty && messagesByConversation.isEmpty;
}

/// Outcome of consolidating legacy multi-conversation snapshots into a single
/// continuous conversation stream per character card.
@immutable
class LunaChatMergeResult {
  const LunaChatMergeResult({
    required this.snapshot,
    required this.changed,
    required this.mergedSourceIdsByTarget,
    this.remappedMessageIdsBySource = const {},
  });

  final LunaChatHistorySnapshot snapshot;
  final bool changed;

  /// Maps each newly merged target conversation ID to the legacy conversation
  /// IDs that were folded into it (oldest to newest).
  final Map<String, List<String>> mergedSourceIdsByTarget;
  final Map<String, Map<String, String>> remappedMessageIdsBySource;
}

/// Atomic permanent on-disk persistence for Luna's conversation history and
/// conversation-owned photo/GIF attachments.
///
/// - History uses immutable message blocks and a small atomically replaced
///   manifest. A previous manifest provides recovery for the last commit.
/// - Photos/GIFs are copied from Android's evictable cache into per-conversation
///   storage. Deleting a conversation removes its permanent media directory.
class LunaChatStorage {
  const LunaChatStorage._();

  static const String _coreSubdir = 'luna_core';
  static const String _mediaSubdir = 'luna_chat_media';
  static const String _groupMediaSubdir = 'luna_group_media';
  static const String _avatarsSubdir = 'luna_avatars';
  static const String _historyFileName = 'chat_history.json';
  static const String _groupHistorySubdir = 'group_history';
  static final RegExp _groupIdSegment = RegExp(r'^[a-z0-9][a-z0-9_-]{0,95}$');
  static final RegExp _unsafePathCharacter = RegExp(r'[^a-zA-Z0-9._-]');
  static final RegExp _pathSeparator = RegExp(r'[/\\]');
  static final RegExp _avatarExt = RegExp(r'\.[a-zA-Z0-9]{1,8}$');

  static String? _cachedStorageDir;
  static Future<String?>? _resolvingStorageDir;
  static Future<LunaChatHistorySnapshot?>? _reader;
  static bool _historyReadFailed = false;
  static _CommittedHistory? _committedHistory;
  static Future<bool>? _writer;
  static LunaChatHistorySnapshot? _pendingSnapshot;
  static bool _discardBackup = false;
  static Future<void>? _mediaOperations;
  static final _groupOperations = <String, Future<void>>{};

  /// Test-only storage root override so unit/widget tests can verify real
  /// disk roundtrip persistence & deletion cleanly in a temporary directory.
  @visibleForTesting
  static String? storageDirOverride;

  static bool get isPersistenceAvailable =>
      Platform.isAndroid || storageDirOverride != null;

  @visibleForTesting
  static int decodedMessageBlocksForTest = 0;

  @visibleForTesting
  static Future<void> waitForMediaWritesForTest() async {
    await _mediaOperations;
  }

  @visibleForTesting
  static void resetForTest() {
    storageDirOverride = null;
    decodedMessageBlocksForTest = 0;
    _cachedStorageDir = null;
    _resolvingStorageDir = null;
    _reader = null;
    _historyReadFailed = false;
    _committedHistory = null;
    _writer = null;
    _pendingSnapshot = null;
    _discardBackup = false;
    _mediaOperations = null;
    _groupOperations.clear();
  }

  static Future<String?> _resolveStorageDir() async {
    if (storageDirOverride != null) {
      return storageDirOverride;
    }
    if (!Platform.isAndroid) return null;
    final cached = _cachedStorageDir;
    if (cached != null) return cached;
    return _resolvingStorageDir ??= _readStorageDir().whenComplete(
      () => _resolvingStorageDir = null,
    );
  }

  static Future<String?> _readStorageDir() async {
    final String? dir = await LunaSecureVault.getStorageDir();
    if (dir != null && dir.trim().isNotEmpty) {
      _cachedStorageDir = dir.trim();
    }
    return _cachedStorageDir;
  }

  static String _sanitizeSegment(String raw) {
    final String cleaned = raw.replaceAll(_unsafePathCharacter, '_');
    return cleaned.isEmpty || cleaned == '.' || cleaned == '..'
        ? 'conv'
        : cleaned;
  }

  static File _historyFile(String storageDir) => File(
    '$storageDir${Platform.pathSeparator}$_coreSubdir${Platform.pathSeparator}$_historyFileName',
  );

  static Directory _conversationMediaDir(
    String storageDir,
    String conversationId,
  ) => Directory(
    '$storageDir${Platform.pathSeparator}$_mediaSubdir${Platform.pathSeparator}${_sanitizeSegment(conversationId)}',
  );

  static Directory _avatarsDir(String storageDir) =>
      Directory('$storageDir${Platform.pathSeparator}$_avatarsSubdir');

  /// Persists a user-picked avatar image into app-private permanent storage
  /// under `<filesDir>/luna_avatars/`.
  static Future<String> persistCharacterAvatar({
    required String cardId,
    required String sourcePath,
  }) => _queueMediaOperation(() async {
    final storageDir = await _resolveStorageDir();
    if (storageDir == null) throw StateError('Avatar storage unavailable.');
    final dir = await _avatarsDir(storageDir).create(recursive: true);
    final String prefix = '${dir.path}${Platform.pathSeparator}';
    final String ext =
        _avatarExt.firstMatch(sourcePath)?.group(0)?.toLowerCase() ?? '.jpg';
    final String fileName =
        '${_sanitizeSegment(cardId)}_${DateTime.now().microsecondsSinceEpoch}$ext';
    final copy = await File(sourcePath).copy('$prefix$fileName');
    return copy.path;
  });

  /// Safely deletes a previously persisted avatar only if it lives inside
  /// Luna's private `luna_avatars/` directory.
  static Future<void> deleteCharacterAvatar(String path) {
    final clean = path.trim();
    if (clean.isEmpty) return Future<void>.value();
    return _queueMediaOperation(() => _deleteCharacterAvatar(clean));
  }

  static Future<void> _deleteCharacterAvatar(String path) async {
    final String? storageDir = await _resolveStorageDir();
    if (storageDir == null) return;
    final Directory dir = _avatarsDir(storageDir);
    if (!await dir.exists()) return;
    try {
      final String ownedRoot = await dir.resolveSymbolicLinks();
      final File target = File(path);
      if (!await target.exists()) return;
      if (await target.parent.resolveSymbolicLinks() == ownedRoot) {
        await target.delete();
      }
    } on FileSystemException {
      // Ignore already-evicted or missing files.
    }
  }

  /// Merges legacy multi-conversation histories so every character card owns at
  /// most one continuous conversation thread, preserving chronological order,
  /// media references, reply quotes, recall records, reactions, and pins.
  static LunaChatMergeResult consolidateByCharacterCard(
    LunaChatHistorySnapshot snapshot, {
    required String defaultCardId,
  }) {
    if (snapshot.conversations.isEmpty) {
      return LunaChatMergeResult(
        snapshot: snapshot,
        changed: false,
        mergedSourceIdsByTarget: const {},
      );
    }

    var nextConvSeq = snapshot.conversationSeq;
    var nextMsgSeq = snapshot.messageSeq;
    final Map<String, List<LunaConversationSummary>> byCard = {};
    final groupIds = <String>{};
    for (final conv in snapshot.conversations) {
      if (conv.isGroup) {
        groupIds.add(conv.id);
        continue;
      }
      final String cardId = conv.characterCardIdOr(defaultCardId);
      (byCard[cardId] ??= <LunaConversationSummary>[]).add(conv);
      nextConvSeq = max(
        nextConvSeq,
        _extractTrailingInt(conv.id, 'chat_') ?? 0,
      );
      final messages = snapshot.messagesByConversation[conv.id];
      if (messages != null && messages is! _StoredMessages) {
        for (final message in messages) {
          nextMsgSeq = max(nextMsgSeq, messageSequence(message.id) ?? 0);
        }
      }
    }

    var changed =
        nextConvSeq != snapshot.conversationSeq ||
        nextMsgSeq != snapshot.messageSeq;
    final consolidatedById = <String, LunaConversationSummary>{};
    final consolidatedMsgs = <String, List<LunaChatMessage>>{
      for (final id in groupIds) id: ?snapshot.messagesByConversation[id],
    };
    final Map<String, List<String>> mergedSourcesByTarget = {};
    final Map<String, String> remappedConvId = {};
    final remappedMessageIdsBySource = <String, Map<String, String>>{};

    List<LunaChatMessage> uniqueMessages(String sourceId, Set<String> usedIds) {
      final messages = snapshot.messagesByConversation[sourceId] ?? const [];
      final remap = <String, String>{};
      final firstDuplicate = messages.indexWhere((m) => !usedIds.add(m.id));
      if (firstDuplicate < 0) return messages;
      final updated = <LunaChatMessage>[
        ...messages.take(firstDuplicate),
        for (final message in messages.skip(firstDuplicate))
          _remapMessageIds(
            message,
            usedIds,
            remap,
            () => 'msg_${++nextMsgSeq}',
          ),
      ];
      changed = true;
      remappedMessageIdsBySource[sourceId] = remap;
      return List.unmodifiable(updated);
    }

    int? earliestMessageTime(String convId) {
      final msgs = snapshot.messagesByConversation[convId];
      if (msgs == null) return null;
      int? earliest;
      for (final m in msgs) {
        final t = m.sentAtMs;
        if (t != null && (earliest == null || t < earliest)) {
          earliest = t;
        }
      }
      return earliest;
    }

    int convOrderSeq(String convId) =>
        _extractTrailingInt(convId, 'chat_') ?? 0;

    for (final MapEntry(key: cardId, value: group) in byCard.entries) {
      if (group.length == 1) {
        final only = group.single;
        final normalized = only.characterCardId != cardId || only.isArchived
            ? only.copyWith(characterCardId: cardId, isArchived: false)
            : only;
        if (normalized != only) changed = true;
        consolidatedById[normalized.id] = normalized;
        final messages = snapshot.messagesByConversation[only.id];
        consolidatedMsgs[normalized.id] =
            messages is _StoredMessages && messages.uniqueIds
            ? messages
            : uniqueMessages(only.id, {});
        remappedConvId[only.id] = normalized.id;
        continue;
      }

      changed = true;
      final indexed = [
        for (var i = 0; i < group.length; i++)
          (
            conv: group[i],
            origIndex: i,
            earliest: earliestMessageTime(group[i].id),
          ),
      ];
      indexed.sort((a, b) {
        final ta = a.earliest;
        final tb = b.earliest;
        if (ta != null && tb != null && ta != tb) return ta.compareTo(tb);
        if (ta != null && tb == null) return -1;
        if (ta == null && tb != null) return 1;
        final sa = convOrderSeq(a.conv.id);
        final sb = convOrderSeq(b.conv.id);
        if (sa != sb) return sa.compareTo(sb);
        // Newer conversations were inserted at index 0, so reverse original order.
        return b.origIndex.compareTo(a.origIndex);
      });

      String mergedId;
      do {
        mergedId = 'chat_${++nextConvSeq}';
      } while (groupIds.contains(mergedId));
      final bool isPinned = group.any((c) => c.isPinned);
      final List<LunaChatMessage> mergedMessages = [];
      final Set<String> usedMessageIds = {};
      final List<String> sourceIds = [];

      for (final item in indexed) {
        sourceIds.add(item.conv.id);
        remappedConvId[item.conv.id] = mergedId;
        mergedMessages.addAll(uniqueMessages(item.conv.id, usedMessageIds));
      }

      final newestConv = indexed.last.conv;
      consolidatedById[mergedId] = LunaConversationSummary(
        id: mergedId,
        title: newestConv.title,
        characterCardId: cardId,
        isPinned: isPinned,
        hasUnread: group.any((c) => c.hasUnread),
      );
      consolidatedMsgs[mergedId] = List<LunaChatMessage>.unmodifiable(
        mergedMessages,
      );
      mergedSourcesByTarget[mergedId] = List<String>.unmodifiable(sourceIds);
    }

    final String? nextActive = snapshot.activeConversationId == null
        ? null
        : (remappedConvId[snapshot.activeConversationId!] ??
              snapshot.activeConversationId);
    if (nextActive != snapshot.activeConversationId) changed = true;

    final emittedIds = <String>{};
    return LunaChatMergeResult(
      snapshot: LunaChatHistorySnapshot(
        conversations: List<LunaConversationSummary>.unmodifiable([
          for (final conversation in snapshot.conversations)
            if (emittedIds.add(
              remappedConvId[conversation.id] ?? conversation.id,
            ))
              consolidatedById[remappedConvId[conversation.id]] ?? conversation,
        ]),
        messagesByConversation: Map<String, List<LunaChatMessage>>.unmodifiable(
          consolidatedMsgs,
        ),
        activeConversationId: nextActive,
        conversationSeq: nextConvSeq,
        messageSeq: nextMsgSeq,
        messageIdsNormalized: true,
        sentComposerDrafts: snapshot.sentComposerDrafts,
      ),
      changed: changed,
      mergedSourceIdsByTarget: Map<String, List<String>>.unmodifiable(
        mergedSourcesByTarget,
      ),
      remappedMessageIdsBySource: remappedMessageIdsBySource,
    );
  }

  static int? messageSequence(String id) => _extractTrailingInt(id, 'msg_');

  static LunaChatMessage _remapMessageIds(
    LunaChatMessage message,
    Set<String> usedIds,
    Map<String, String> remap,
    String Function() allocateId,
  ) {
    var id = message.id;
    if (!usedIds.add(id)) {
      id = allocateId();
      usedIds.add(id);
      remap[message.id] = id;
    }
    final replyTo = remap[message.replyToMessageId] ?? message.replyToMessageId;
    final group = remap[message.replyGroupId] ?? message.replyGroupId;
    final interjection =
        remap[message.interjectedDuringReplyId] ??
        message.interjectedDuringReplyId;
    final turn = remap[message.replyTurnId] ?? message.replyTurnId;
    if (id == message.id &&
        replyTo == message.replyToMessageId &&
        group == message.replyGroupId &&
        interjection == message.interjectedDuringReplyId &&
        turn == message.replyTurnId) {
      return message;
    }
    return LunaChatMessage(
      id: id,
      sender: message.sender,
      text: message.text,
      photos: message.photos,
      sticker: message.sticker,
      senderCardId: message.senderCardId,
      senderName: message.senderName,
      mentionedCardIds: message.mentionedCardIds,
      isMentionAll: message.isMentionAll,
      mentionsUser: message.mentionsUser,
      groupMentionRanges: message.groupMentionRanges,
      isSystemEvent: message.isSystemEvent,
      groupPosition: message.groupPosition,
      groupReactions: message.groupReactions,
      groupRecalled: message.groupRecalled,
      reactionEmoji: message.reactionEmoji,
      sentAtMs: message.sentAtMs,
      sentAtOffsetMinutes: message.sentAtOffsetMinutes,
      localDate: message.localDate,
      recall: message.recall,
      replyToMessageId: replyTo,
      replyGroupId: group,
      interjectedDuringReplyId: interjection,
      replyTurnId: turn,
      replyState: message.replyState,
      replyDeferred: message.replyDeferred,
      deliveryTiming: message.deliveryTiming,
    );
  }

  /// Promotes any photo/GIF currently living in volatile cache into permanent
  /// conversation-scoped storage under `<filesDir>/luna_chat_media/<convId>/`.
  static Future<List<LunaPickedPhoto>> persistConversationPhotos({
    required String conversationId,
    required List<LunaPickedPhoto> photos,
  }) {
    if (photos.isEmpty) return Future<List<LunaPickedPhoto>>.value(photos);
    return _queueMediaOperation(
      () => _persistConversationPhotos(conversationId, photos),
    );
  }

  static Future<LunaStickerAttachment> persistConversationSticker({
    required String conversationId,
    required String filePath,
    required String thumbPath,
    required String sha256,
    String? mimeType,
    String? stickerId,
    String? description,
    required bool isAnimated,
    required int width,
    required int height,
  }) => _queueMediaOperation(() async {
    final dir = await _resolveStorageDir();
    if (dir == null) throw StateError('Chat media storage unavailable.');
    final media = await _conversationMediaDir(
      dir,
      conversationId,
    ).create(recursive: true);
    final prefix =
        '${media.path}${Platform.pathSeparator}sticker_${_sanitizeSegment(sha256)}';
    final extension = _avatarExt.firstMatch(filePath)?.group(0) ?? '.img';
    final image = await _copyStickerFile(filePath, '$prefix$extension');
    final thumbnail = await _copyStickerFile(thumbPath, '$prefix.thumb.png');
    return LunaStickerAttachment(
      filePath: image,
      thumbPath: thumbnail,
      isAnimated: isAnimated,
      width: width,
      height: height,
      sha256: sha256,
      mimeType: mimeType,
      stickerId: stickerId,
      description: description,
    );
  });

  static Future<String> _copyStickerFile(
    String source,
    String destination,
  ) async {
    if (!await File(destination).exists()) {
      final temporary = File('$destination.tmp');
      try {
        await File(source).copy(temporary.path);
        await temporary.rename(destination);
      } on FileSystemException {
        try {
          await temporary.delete();
        } on PathNotFoundException {
          // The copy can fail before creating its target.
        }
        rethrow;
      }
    }
    return destination;
  }

  static Future<T> _queueMediaOperation<T>(Future<T> Function() run) {
    final previous = _mediaOperations;
    final result = () async {
      if (previous != null) await previous;
      return run();
    }();
    late final Future<void> tail;
    void release() {
      if (identical(_mediaOperations, tail)) _mediaOperations = null;
    }

    // The caller receives the operation's error, and the queue can continue.
    tail = result.then<void>(
      (_) => release(),
      onError: (Object _, StackTrace _) => release(),
    );
    _mediaOperations = tail;
    return result;
  }

  static Future<List<LunaPickedPhoto>> _persistConversationPhotos(
    String conversationId,
    List<LunaPickedPhoto> photos,
  ) async {
    final String? storageDir = await _resolveStorageDir();
    if (storageDir == null) throw StateError('Chat media storage unavailable.');

    return _persistOwnedPhotos(
      _conversationMediaDir(storageDir, conversationId),
      photos,
    );
  }

  /// Copies local photos into the same group-owned directory as Rust stickers.
  static Future<List<LunaPickedPhoto>> persistGroupPhotos(
    String groupId,
    List<LunaPickedPhoto> photos, {
    String? messageId,
  }) async {
    _requireGroupId(groupId);
    if (photos.isEmpty) return photos;
    final root = await _resolveStorageDir();
    if (root == null) throw StateError('Group media storage unavailable.');
    final directory = _joinHistoryPath(
      _joinHistoryPath(root, _groupMediaSubdir),
      groupId,
    );
    if (messageId == null) {
      return _persistOwnedPhotos(Directory(directory), photos);
    }
    _requireGroupId(messageId);
    final owned = Directory(_joinHistoryPath(directory, messageId));
    final saved = await _persistOwnedPhotos(owned, photos);
    final manifest = File(_joinHistoryPath(owned.path, 'photos.json'));
    final temp = File('${manifest.path}.tmp');
    await temp.writeAsString(
      jsonEncode([
        for (final photo in saved)
          {'file': photo.path.split(_pathSeparator).last, 'name': photo.name},
      ]),
      flush: true,
    );
    await temp.rename(manifest.path);
    return saved;
  }

  /// A commit can survive a process stop before the mirrored feed is written.
  static Future<List<LunaPickedPhoto>> loadGroupPhotos(
    String groupId,
    String messageId,
  ) async {
    _requireGroupId(groupId);
    // Only G2 clients create message-owned photo directories. Older rows use
    // the previous snapshot and have no independent photo manifest.
    if (!_groupIdSegment.hasMatch(messageId)) return const [];
    final root = await _resolveStorageDir();
    if (root == null) return const [];
    final path = _joinHistoryPath(
      _joinHistoryPath(_joinHistoryPath(root, _groupMediaSubdir), groupId),
      messageId,
    );
    final String source;
    try {
      source = await File(_joinHistoryPath(path, 'photos.json')).readAsString();
    } on PathNotFoundException {
      return const [];
    }
    return [
      for (final item in jsonDecode(source) as List)
        if (item case {'file': final String leaf, 'name': final String name}
            when _sanitizeSegment(leaf) == leaf)
          LunaPickedPhoto(path: _joinHistoryPath(path, leaf), name: name),
    ];
  }

  static Future<void> discardGroupPhotos(
    String groupId,
    String messageId,
  ) async {
    _requireGroupId(groupId);
    _requireGroupId(messageId);
    final root = await _resolveStorageDir();
    if (root == null) return;
    final path = _joinHistoryPath(
      _joinHistoryPath(_joinHistoryPath(root, _groupMediaSubdir), groupId),
      messageId,
    );
    try {
      await Directory(path).delete(recursive: true);
    } on PathNotFoundException {
      // The source copy can fail before the directory is created.
    }
  }

  static Future<Map<String, LunaGroupListPreference>>
  loadGroupListPreferences() async {
    final root = await _resolveStorageDir();
    if (root == null) return {};
    final String source;
    try {
      source = await _groupListFile(root).readAsString();
    } on PathNotFoundException {
      return {};
    }
    return {
      for (final MapEntry(:key, :value)
          in (jsonDecode(source) as Map<String, dynamic>).entries)
        if (value is Map)
          key: (
            pinned: value['pinned'] == true,
            readThrough: value['readThrough'] as String?,
          ),
    };
  }

  static Future<void> saveGroupListPreferences(
    Map<String, LunaGroupListPreference> preferences,
  ) {
    final snapshot = jsonEncode({
      for (final MapEntry(:key, :value) in preferences.entries)
        key: {'pinned': value.pinned, 'readThrough': ?value.readThrough},
    });
    return _queueMediaOperation(() async {
      final root = await _resolveStorageDir();
      if (root == null) return;
      final file = _groupListFile(root);
      await file.parent.create(recursive: true);
      final temp = File('${file.path}.tmp');
      await temp.writeAsString(snapshot, flush: true);
      await temp.rename(file.path);
    });
  }

  static File _groupListFile(String root) => File(
    _joinHistoryPath(_joinHistoryPath(root, _coreSubdir), 'group_list.json'),
  );

  static Future<List<LunaPickedPhoto>> _persistOwnedPhotos(
    Directory mediaDir,
    List<LunaPickedPhoto> photos,
  ) async {
    await mediaDir.create(recursive: true);
    final String mediaDirPrefix = '${mediaDir.path}${Platform.pathSeparator}';
    final List<LunaPickedPhoto> result = <LunaPickedPhoto>[];
    final created = <File>[];
    try {
      for (int i = 0; i < photos.length; i++) {
        final LunaPickedPhoto photo = photos[i];
        if (photo.path.startsWith(mediaDirPrefix)) {
          result.add(photo);
          continue;
        }
        final String leaf = _sanitizeSegment(
          photo.path.split(_pathSeparator).last,
        );
        final String uniqueName =
            '${DateTime.now().microsecondsSinceEpoch}_${i}_$leaf';
        final File dest = File('$mediaDirPrefix$uniqueName');
        created.add(dest);
        await File(photo.path).copy(dest.path);
        result.add(LunaPickedPhoto(path: dest.path, name: photo.name));
      }
    } on FileSystemException {
      for (final file in created) {
        try {
          await file.delete();
        } on PathNotFoundException {
          // A failed copy may leave no file at its destination.
        } on FileSystemException {
          LunaDiagnostics.record(LunaEvent.storageFailed);
        }
      }
      rethrow;
    }
    return List<LunaPickedPhoto>.unmodifiable(result);
  }

  /// Loads persisted conversations & messages from disk, returning `null` if
  /// no saved history exists yet or storage is unavailable (headless tests).
  static Future<LunaChatHistorySnapshot?> load() {
    if (!Platform.isAndroid && storageDirOverride == null) {
      return Future<LunaChatHistorySnapshot?>.value();
    }
    return _reader ??= _loadWhenIdle().whenComplete(() => _reader = null);
  }

  /// Loads the local message snapshot for a SQLite-owned group.
  static Future<List<LunaChatMessage>> loadGroupMessages(String groupId) =>
      _withGroupHistory(
        groupId,
        (path) => Isolate.run(() => _readGroupMessages(path)),
      );

  /// Replaces a group's local message snapshot in its own commit.
  static Future<void> saveGroupMessages(
    String groupId,
    List<LunaChatMessage> messages,
  ) {
    final snapshot = List<LunaChatMessage>.unmodifiable(messages);
    return _withGroupHistory(
      groupId,
      (path) => Isolate.run(() => _writeGroupMessages(path, snapshot)),
    );
  }

  /// Clears the Flutter snapshot. Rust owns group metadata and archived media.
  static Future<void> clearGroupMessages(String groupId) =>
      _withGroupHistory(groupId, (path) async {
        for (final file in [File('$path.tmp'), File(path)]) {
          try {
            await file.delete();
          } on PathNotFoundException {
            // Clearing an already absent snapshot is idempotent.
          }
        }
      });

  static Future<T> _withGroupHistory<T>(
    String groupId,
    Future<T> Function(String path) operation,
  ) async {
    _requireGroupId(groupId);
    final previous = _groupOperations[groupId];
    final result = () async {
      if (previous != null) await previous;
      final storageDir = await _resolveStorageDir();
      if (storageDir == null) throw StateError('Group history unavailable.');
      final directory = _joinHistoryPath(
        _historyFile(storageDir).parent.path,
        _groupHistorySubdir,
      );
      return operation(_joinHistoryPath(directory, 'group_$groupId.json'));
    }();
    late final Future<void> tail;
    void release() {
      if (identical(_groupOperations[groupId], tail)) {
        _groupOperations.remove(groupId);
      }
    }

    tail = result.then<void>(
      (_) => release(),
      onError: (Object _, StackTrace _) => release(),
    );
    _groupOperations[groupId] = tail;
    return result;
  }

  static void _requireGroupId(String groupId) {
    if (!_groupIdSegment.hasMatch(groupId)) {
      throw ArgumentError.value(groupId, 'groupId', 'Invalid group ID.');
    }
  }

  static List<LunaChatMessage> _readGroupMessages(String path) {
    final Uint8List bytes;
    try {
      bytes = File(path).readAsBytesSync();
    } on PathNotFoundException {
      return const [];
    }
    if (_historyDecoder.convert(bytes) case {
      'version': 1,
      'messages': final List<Object?> rows,
    }) {
      return List.unmodifiable([
        for (final row in rows)
          _decodeMessage(row, () => null, isGroup: true) ??
              (throw const FormatException('Invalid group message.')),
      ]);
    }
    throw const FormatException('Invalid group history snapshot.');
  }

  static void _writeGroupMessages(String path, List<LunaChatMessage> messages) {
    final bytes = JsonUtf8Encoder(
      null,
      _encodeHistoryValue,
    ).convert({'version': 1, 'messages': messages});
    final temporary = File('$path.tmp');
    temporary.parent.createSync(recursive: true);
    try {
      temporary.writeAsBytesSync(bytes, flush: true);
      temporary.renameSync(path);
    } catch (_) {
      _discardObsolete([temporary]);
      rethrow;
    }
  }

  /// History rows eligible for the memory index, in their original order.
  /// A persisted history can translate indexes without visiting earlier rows.
  static List<LunaChatMessage> messagesForMemory(
    List<LunaChatMessage> history,
  ) {
    if (history is _StoredMessages) return _MemoryHistoryMessages(history);
    return history
        .where((message) => message.replyTurnId == null)
        .toList(growable: false);
  }

  static Iterable<LunaChatMessage> deferredReplyMessages(
    List<LunaChatMessage> messages,
  ) => messages is _StoredMessages
      ? messages._deferred.map((index) => messages[index])
      : messages.where((m) => m.replyDeferred);

  static Iterable<int> recalledMemoryPositions(
    List<LunaChatMessage> messages,
    int count,
  ) {
    if (messages is _MemoryHistoryMessages) {
      return messages.recalledBefore(count);
    }
    return messages
        .take(count)
        .indexed
        .where((entry) => entry.$2.isRecalled)
        .map((entry) => entry.$1);
  }

  static Future<LunaChatHistorySnapshot?> _loadWhenIdle() async {
    final Future<bool>? writer = _writer;
    if (writer != null) await writer;
    try {
      final String? storageDir = await _resolveStorageDir();
      final loaded = storageDir == null
          ? null
          : await Isolate.run(
              () => _readHistory(storageDir),
              debugName: 'Luna history reader',
            );
      if (_committedHistory?.index.token != loaded?.index.token) {
        _committedHistory = loaded;
      }
      _historyReadFailed = false;
      return loaded?.snapshot;
    } catch (_) {
      _historyReadFailed = true;
      _pendingSnapshot = null;
      _discardBackup = false;
      rethrow;
    }
  }

  /// Serializes writes and coalesces queued snapshots into the newest one.
  /// Returns false if the latest snapshot could not be committed. A later
  /// save or flush can retry the pending write.
  static Future<bool> save(
    LunaChatHistorySnapshot snapshot, {
    bool discardBackup = false,
  }) {
    if (_historyReadFailed ||
        (!Platform.isAndroid && storageDirOverride == null)) {
      return Future<bool>.value(false);
    }
    _pendingSnapshot = snapshot;
    _discardBackup |= discardBackup;
    return _writer ??= _drainWrites();
  }

  static Future<bool> flushPending() {
    if (_pendingSnapshot == null) return _writer ?? Future<bool>.value(true);
    return _writer ??= _drainWrites();
  }

  static Future<bool> _drainWrites() async {
    try {
      final Future<LunaChatHistorySnapshot?>? reader = _reader;
      if (reader != null) await reader;
      final String? storageDir = await _resolveStorageDir();
      if (storageDir == null) return false;
      while (_pendingSnapshot != null) {
        final LunaChatHistorySnapshot snapshot = _pendingSnapshot!;
        final bool discardBackup = _discardBackup;
        _pendingSnapshot = null;
        _discardBackup = false;
        try {
          final current = _committedHistory;
          final plan = _planHistoryWrite(storageDir, snapshot, current);
          if (discardBackup ||
              current == null ||
              current.index.token.isEmpty ||
              plan.changed.isNotEmpty ||
              !_sameMetadata(snapshot, current.snapshot) ||
              !_sameReferences(plan.index, current.index)) {
            final index = await _commitHistoryInBackground(plan, discardBackup);
            _committedHistory = _CommittedHistory(index, snapshot);
          }
        } catch (error) {
          _logWriteFailure(error);
          // Planning can reject a snapshot before the isolate is started.
          // Let already queued saves join this drain before publishing failure.
          await Future<void>.value();
          // Carry the backup policy forward even if a newer snapshot arrived.
          _discardBackup |= discardBackup;
          if (_pendingSnapshot == null) {
            _pendingSnapshot = snapshot;
            return false;
          }
        }
      }
      return true;
    } catch (error) {
      // A reader or storage lookup can fail before the pending write is taken.
      _logWriteFailure(error);
      return false;
    } finally {
      _writer = null;
    }
  }

  static void _logWriteFailure(Object error) {
    if (kDebugMode) {
      final reason = error is PlatformException
          ? error.code
          : error.runtimeType;
      debugPrint('[LunaChatStorage] History write failed ($reason)');
    }
  }

  /// Completely deletes all persisted media files belonging to a deleted
  /// conversation (both permanent `luna_chat_media/<convId>/` directory and
  /// any unpromoted cached attachments explicitly referenced by its messages).
  static Future<void> deleteConversationMedia(
    String conversationId, {
    List<LunaChatMessage> deletedMessages = const <LunaChatMessage>[],
  }) {
    return _queueMediaOperation(
      () => _deleteConversationMedia(conversationId, deletedMessages),
    );
  }

  static Future<void> _deleteConversationMedia(
    String conversationId,
    List<LunaChatMessage> deletedMessages,
  ) async {
    final String? storageDir = await _resolveStorageDir();
    if (storageDir == null) return;
    final Directory mediaDir = _conversationMediaDir(
      storageDir,
      conversationId,
    );
    try {
      if (await mediaDir.exists()) await mediaDir.delete(recursive: true);
    } on FileSystemException {
      if (kDebugMode) debugPrint('[LunaChatStorage] Media removal failed');
    }

    await LunaComposerDrafts._deleteOwnedPhotos(storageDir, [
      for (final message in deletedMessages) ...message.photos,
    ]);

    // Also delete any remaining files inside luna_chat_media/ referenced by
    // deletedMessages (for instance photos retained from earlier migrations).
    final Directory mediaRoot = Directory(
      '$storageDir${Platform.pathSeparator}$_mediaSubdir',
    );
    if (await mediaRoot.exists()) {
      try {
        final String ownedMediaRoot = await mediaRoot.resolveSymbolicLinks();
        final String rootPrefix = '$ownedMediaRoot${Platform.pathSeparator}';
        final paths = <String>{
          for (final message in deletedMessages) ...[
            for (final photo in message.photos) photo.path,
            if (message.sticker case final sticker?) ...[
              sticker.filePath,
              sticker.thumbPath,
            ],
          ],
        };
        for (final path in paths) {
          if (path.isEmpty) continue;
          try {
            final file = File(path);
            if (!await file.exists()) continue;
            final resolved = await file.resolveSymbolicLinks();
            if (resolved.startsWith(rootPrefix)) {
              await file.delete();
            }
          } on FileSystemException {
            // Ignore already-deleted files.
          }
        }
      } on FileSystemException {
        // Ignore if media root cannot be resolved.
      }
    }

    // The Android picker stores its temporary copies directly in cache/picked_photos.
    final String separator = Platform.pathSeparator;
    final Directory cacheDir = Directory(
      '${Directory(storageDir).parent.path}${separator}cache${separator}picked_photos',
    );
    if (!await cacheDir.exists()) return;
    final String ownedParent;
    try {
      ownedParent = await cacheDir.resolveSymbolicLinks();
    } on FileSystemException {
      return;
    }
    for (final LunaChatMessage message in deletedMessages) {
      for (final LunaPickedPhoto photo in message.photos) {
        if (photo.path.isEmpty) continue;
        try {
          final File file = File(photo.path);
          if (await file.parent.resolveSymbolicLinks() == ownedParent) {
            await file.delete();
          }
        } on FileSystemException {
          // A cached photo may already have been evicted by Android.
        }
      }
    }
  }

  // Let the encoder walk the immutable lists and create one record at a time.
  static Object _encodeHistoryValue(Object? value) => switch (value) {
    LunaConversationSummary c => {
      'id': c.id,
      if (c.groupId case final groupId?)
        'groupId': groupId
      else
        'title': c.title,
      'isPinned': c.isPinned,
      'isArchived': c.isArchived,
      if (c.hasUnread) 'hasUnread': true,
      if (!c.isGroup && c.characterCardId != null)
        'characterCardId': c.characterCardId,
    },
    LunaChatMessage m => {
      'id': m.id,
      'sender': m.sender.name,
      'text': m.text,
      'senderCardId': ?m.senderCardId,
      'senderName': ?m.senderName,
      if (m.mentionedCardIds.isNotEmpty) 'mentionedCardIds': m.mentionedCardIds,
      if (m.isMentionAll) 'isMentionAll': true,
      if (m.mentionsUser) 'mentionsUser': true,
      if (m.groupMentionRanges.isNotEmpty)
        'groupMentionRanges': [
          for (final range in m.groupMentionRanges)
            {'start': range.start, 'end': range.end, 'cardId': range.cardId},
        ],
      if (m.isSystemEvent) 'isSystemEvent': true,
      'groupPosition': ?m.groupPosition,
      if (m.groupReactions.isNotEmpty) 'groupReactions': m.groupReactions,
      if (m.groupRecalled) 'groupRecalled': true,
      if (m.sentAtMs != null) 'sentAtMs': m.sentAtMs,
      if (m.sentAtOffsetMinutes != null)
        'sentAtOffsetMinutes': m.sentAtOffsetMinutes,
      if (m.localDate != null) 'localDate': m.localDate,
      if (m.replyToMessageId != null) 'replyToMessageId': m.replyToMessageId,
      if (m.replyGroupId != null) 'replyGroupId': m.replyGroupId,
      if (m.interjectedDuringReplyId != null)
        'interjectedDuringReplyId': m.interjectedDuringReplyId,
      if (m.replyTurnId != null) 'replyTurnId': m.replyTurnId,
      if (m.replyState != null) 'replyState': m.replyState!.name,
      if (m.replyDeferred) 'replyDeferred': true,
      if (m.replyDeferred && m.deliveryTiming != null)
        'deliveryTiming': {
          'typingAtMs': m.deliveryTiming!.typingAtMs,
          'deliverAtMs': m.deliveryTiming!.deliverAtMs,
          if (m.deliveryTiming!.pauseAtMs != null)
            'pauseAtMs': m.deliveryTiming!.pauseAtMs,
          if (m.deliveryTiming!.resumeAtMs != null)
            'resumeAtMs': m.deliveryTiming!.resumeAtMs,
          if (m.deliveryTiming!.recallUntilMs != null)
            'recallUntilMs': m.deliveryTiming!.recallUntilMs,
        },
      if (m.recall case final recall?)
        'recall': {'text': recall.text, 'atMs': recall.atMs},
      if (m.reactionEmoji != null && m.reactionEmoji!.trim().isNotEmpty)
        'reactionEmoji': m.reactionEmoji,
      if (m.photos.isNotEmpty) 'photos': m.photos,
      if (m.sticker != null) 'sticker': m.sticker,
    },
    LunaPickedPhoto p => {'path': p.path, 'name': p.name},
    LunaStickerAttachment sticker => {
      'filePath': sticker.filePath,
      'thumbPath': sticker.thumbPath,
      'isAnimated': sticker.isAnimated,
      'width': sticker.width,
      'height': sticker.height,
      'sha256': ?sticker.sha256,
      'mimeType': ?sticker.mimeType,
      'stickerId': ?sticker.stickerId,
      'description': ?sticker.description,
    },
    _ => throw JsonUnsupportedObjectError(value),
  };

  static LunaChatHistorySnapshot _decodeSnapshot(
    Map<String, dynamic> map, {
    Map<String, List<LunaChatMessage>>? blocks,
  }) {
    final List<LunaConversationSummary> conversations =
        <LunaConversationSummary>[];
    final Set<String> validIds = <String>{};
    final groupIds = <String>{};
    final Object? rawConvs = map['conversations'];
    if (rawConvs is List<Object?>) {
      for (final Object? item in rawConvs) {
        if (item is! Map<Object?, Object?>) continue;
        final String id = (item['id'] as String? ?? '').trim();
        if (id.isEmpty || !validIds.add(id)) continue;
        final groupId = _storedGroupId(item['groupId']);
        if (groupId != null) groupIds.add(id);
        final String title = (item['title'] as String? ?? '新对话').trim();
        final Object? characterCardId = item['characterCardId'];
        conversations.add(
          LunaConversationSummary(
            id: id,
            title: groupId != null ? '' : (title.isEmpty ? '新对话' : title),
            isPinned: item['isPinned'] == true,
            isArchived: item['isArchived'] == true,
            hasUnread: item['hasUnread'] == true,
            characterCardId: groupId == null && characterCardId is String
                ? characterCardId
                : null,
            groupId: groupId,
          ),
        );
      }
    }

    int maxConvSeq = (map['conversationSeq'] as num?)?.toInt() ?? 0;
    for (final LunaConversationSummary c in conversations) {
      if (c.isGroup) continue;
      final int? n = _extractTrailingInt(c.id, 'chat_');
      if (n != null && n > maxConvSeq) maxConvSeq = n;
    }

    final Map<String, List<LunaChatMessage>> messagesByConv =
        <String, List<LunaChatMessage>>{};
    if (blocks != null) {
      for (final MapEntry(:key, :value) in blocks.entries) {
        if (validIds.contains(key)) messagesByConv[key] = value;
      }
    } else if (map['messagesByConversation']
        case final Map<Object?, Object?> raw) {
      for (final MapEntry(:key, :value) in raw.entries) {
        if (key is! String ||
            !validIds.contains(key) ||
            value is! List<Object?>) {
          continue;
        }
        final parsed = <LunaChatMessage>[];
        for (final rawMessage in value) {
          final message = _decodeMessage(
            rawMessage,
            () => parsed.lastOrNull,
            isGroup: groupIds.contains(key),
          );
          if (message == null) continue;
          parsed.add(message);
        }
        messagesByConv[key] = List.unmodifiable(parsed);
      }
    }

    var maxMsgSeq = (map['messageSeq'] as num?)?.toInt() ?? 0;
    if (blocks == null) {
      for (final MapEntry(key: id, value: messages) in messagesByConv.entries) {
        if (groupIds.contains(id)) continue;
        for (final message in messages) {
          maxMsgSeq = max(maxMsgSeq, messageSequence(message.id) ?? 0);
        }
      }
    }

    final String? savedActive = map['activeConversationId'] as String?;
    final String? activeId =
        (savedActive != null &&
            validIds.contains(savedActive) &&
            !conversations.any(
              (LunaConversationSummary c) =>
                  c.id == savedActive && c.isArchived,
            ))
        ? savedActive
        : null;

    final sentDrafts = map['sentComposerDrafts'];
    return LunaChatHistorySnapshot(
      conversations: conversations,
      messagesByConversation: messagesByConv,
      activeConversationId: activeId,
      conversationSeq: maxConvSeq,
      messageSeq: maxMsgSeq,
      messageIdsNormalized: map['uniqueMessageIds'] == true,
      sentComposerDrafts: {
        if (sentDrafts is Map<Object?, Object?>)
          for (final MapEntry(:key, :value) in sentDrafts.entries)
            if (key is String && value is int && value > 0) key: value,
      },
    );
  }

  static List<LunaMentionRange> _readGroupMentionRanges(
    Object? saved,
    String text,
  ) {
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
              end > start + 1 &&
              end <= text.length &&
              (text[start] == '@' || text[start] == '＠')) {
        ranges.add((start: start, end: end, cardId: id));
        previousEnd = end;
      }
    }
    return List.unmodifiable(ranges);
  }

  static LunaChatMessage? _decodeMessage(
    Object? raw,
    LunaChatMessage? Function() previous, {
    bool isGroup = false,
  }) {
    if (raw is! Map<Object?, Object?>) return null;
    final entry = raw;
    final id = (entry['id'] as String? ?? '').trim();
    if (id.isEmpty) return null;
    final seq = _extractTrailingInt(id, 'msg_');
    final LunaMessageSender sender = _storedAi(entry)
        ? LunaMessageSender.ai
        : LunaMessageSender.user;
    final String rawText = entry['text'] as String? ?? '';
    final String text = sender == LunaMessageSender.ai
        ? LunaDirectiveSanitizer.restoreAssistantText(rawText)
        : rawText;
    final reaction = (entry['reactionEmoji'] as String?)?.trim();
    final photos = _decodePhotos(entry['photos']);
    final sticker = switch (entry['sticker']) {
      {
        'filePath': final String path,
        'thumbPath': final String thumb,
        'isAnimated': final bool animated,
        'width': final int width,
        'height': final int height,
      }
          when path.isNotEmpty && thumb.isNotEmpty && width > 0 && height > 0 =>
        LunaStickerAttachment(
          filePath: path,
          thumbPath: thumb,
          isAnimated: animated,
          width: width,
          height: height,
          sha256: (entry['sticker'] as Map)['sha256'] as String?,
          mimeType: (entry['sticker'] as Map)['mimeType'] as String?,
          stickerId: (entry['sticker'] as Map)['stickerId'] as String?,
          description: (entry['sticker'] as Map)['description'] as String?,
        ),
      _ => null,
    };

    final rawSentAt = entry['sentAtMs'];
    final sentAtMs =
        rawSentAt is int && rawSentAt >= 0 && rawSentAt <= 8_640_000_000_000_000
        ? rawSentAt
        : null;
    final offset = entry['sentAtOffsetMinutes'];
    final localDate = entry['localDate'];
    final replyTo = entry['replyToMessageId'];
    final turnId = isGroup ? null : _storedReplyTurnId(entry['replyTurnId']);
    final rawGroupId = isGroup ? null : entry['replyGroupId'];
    final groupRecalled = isGroup && entry['groupRecalled'] == true;
    final interjectedDuringReplyId = entry['interjectedDuringReplyId'];
    final groupId = rawGroupId is String && rawGroupId.isNotEmpty
        ? rawGroupId
        : null;
    // No user attempt is in flight after a restart. Keep its durable
    // retry group, including snapshots that only stored replyTurnId.
    final replyState =
        sender == LunaMessageSender.user && (groupId != null || turnId != null)
        ? switch (entry['replyState']) {
            'pending' || 'failed' => LunaReplyState.failed,
            _ => null,
          }
        : null;
    String? replyGroupId = replyState == LunaReplyState.failed
        ? turnId ?? groupId
        : groupId;
    if (sender == LunaMessageSender.ai) {
      replyGroupId = groupId ?? turnId;
      // Older snapshots lose the turn ID on completion. Recover the run
      // only when consecutive message IDs trace back to its user bubble.
      if (!isGroup && replyGroupId == null && sentAtMs != null && seq != null) {
        final before = previous();
        if (before != null &&
            _extractTrailingInt(before.id, 'msg_') == seq - 1) {
          replyGroupId = before.isUser ? before.id : before.replyGroupId;
        }
      }
    }
    ({String text, int atMs})? recall;
    if (isGroup ||
        sender == LunaMessageSender.ai && photos.isEmpty && sticker == null) {
      if (entry['recall']
          case {'text': final String text, 'atMs': final int atMs}
          when (isGroup || text.trim().isNotEmpty) && atMs >= 0) {
        recall = (
          text: sender == LunaMessageSender.ai
              ? LunaDirectiveSanitizer.restoreAssistantText(text)
              : text,
          atMs: atMs,
        );
      }
    }
    return LunaChatMessage(
      id: id,
      sender: sender,
      text: recall == null && !groupRecalled ? text : '',
      senderCardId: entry['senderCardId'] as String?,
      senderName: entry['senderName'] as String?,
      mentionedCardIds: switch (entry['mentionedCardIds']) {
        final List<Object?> mentions => List.unmodifiable(
          mentions.whereType<String>(),
        ),
        _ => const [],
      },
      isMentionAll: entry['isMentionAll'] == true,
      mentionsUser: isGroup && entry['mentionsUser'] == true,
      groupMentionRanges: isGroup
          ? _readGroupMentionRanges(entry['groupMentionRanges'], text)
          : const [],
      isSystemEvent: isGroup && entry['isSystemEvent'] == true,
      groupPosition: isGroup && entry['groupPosition'] is int
          ? entry['groupPosition'] as int
          : null,
      groupReactions: switch (entry['groupReactions']) {
        final Map<Object?, Object?> reactions => Map.unmodifiable({
          for (final MapEntry(:key, :value) in reactions.entries)
            if (key is String && value is String) key: value,
        }),
        _ => const {},
      },
      groupRecalled: groupRecalled,
      sentAtMs: sentAtMs,
      sentAtOffsetMinutes:
          offset is int &&
              offset > -Duration.minutesPerDay &&
              offset < Duration.minutesPerDay
          ? offset
          : null,
      localDate: localDate is String ? localDate : null,
      recall: recall,
      replyToMessageId: replyTo is String && replyTo.isNotEmpty && replyTo != id
          ? replyTo
          : null,
      photos: photos,
      sticker: sticker,
      reactionEmoji: reaction == '' ? null : reaction,
      replyGroupId: replyGroupId,
      interjectedDuringReplyId:
          replyState != null &&
              interjectedDuringReplyId is String &&
              interjectedDuringReplyId.isNotEmpty
          ? interjectedDuringReplyId
          : null,
      replyTurnId: sender == LunaMessageSender.ai ? turnId : null,
      replyState: replyState,
      replyDeferred:
          sender == LunaMessageSender.ai &&
          turnId != null &&
          entry['replyDeferred'] == true,
      deliveryTiming: switch (entry['deliveryTiming']) {
        final Map<Object?, Object?> timing &&
                {
                  'typingAtMs': final int typingAt,
                  'deliverAtMs': final int deliverAt,
                }
            when typingAt <= deliverAt =>
          ReplyDeliveryTiming(
            typingAtMs: typingAt,
            deliverAtMs: deliverAt,
            pauseAtMs: switch (timing['pauseAtMs']) {
              final int value => value,
              _ => null,
            },
            resumeAtMs: switch (timing['resumeAtMs']) {
              final int value => value,
              _ => null,
            },
            recallUntilMs: switch (timing['recallUntilMs']) {
              final int value => value,
              _ => null,
            },
          ),
        _ => null,
      },
    );
  }

  static int? _extractTrailingInt(String value, String prefix) {
    if (!value.startsWith(prefix)) return null;
    return int.tryParse(value.substring(prefix.length));
  }

  static List<LunaPickedPhoto> _decodePhotos(Object? rawPhotos) {
    if (rawPhotos is! List<Object?> || rawPhotos.isEmpty) return const [];
    final photos = <LunaPickedPhoto>[];
    for (final p in rawPhotos) {
      if (p is! Map<Object?, Object?>) continue;
      final path = (p['path'] as String? ?? '').trim();
      final name = (p['name'] as String? ?? '').trim();
      if (path.isNotEmpty) photos.add(LunaPickedPhoto(path: path, name: name));
    }
    return List.unmodifiable(photos);
  }
}
