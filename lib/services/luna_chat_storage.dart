import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:isolate';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart' show PlatformException;

import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_directive_sanitizer.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_secure_vault.dart';

part 'luna_composer_drafts.dart';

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
    this.sentComposerDrafts = const {},
  });

  final List<LunaConversationSummary> conversations;
  final Map<String, List<LunaChatMessage>> messagesByConversation;
  final String? activeConversationId;
  final int conversationSeq;
  final int messageSeq;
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
  });

  final LunaChatHistorySnapshot snapshot;
  final bool changed;

  /// Maps each newly merged target conversation ID to the legacy conversation
  /// IDs that were folded into it (oldest to newest).
  final Map<String, List<String>> mergedSourceIdsByTarget;
}

/// Atomic permanent on-disk persistence for Luna's conversation history and
/// conversation-owned photo/GIF attachments.
///
/// - Committed snapshots use a flushed temporary file and rename, with a
///   previous snapshot for recovery. A kill may interrupt an uncommitted write.
/// - Photos/GIFs are copied from Android's evictable cache into per-conversation
///   storage. Deleting a conversation removes its permanent media directory.
class LunaChatStorage {
  const LunaChatStorage._();

  static const int _schemaVersion = 1;
  static const String _coreSubdir = 'luna_core';
  static const String _mediaSubdir = 'luna_chat_media';
  static const String _avatarsSubdir = 'luna_avatars';
  static const String _historyFileName = 'chat_history.json';
  static final RegExp _unsafePathCharacter = RegExp(r'[^a-zA-Z0-9._-]');
  static final RegExp _pathSeparator = RegExp(r'[/\\]');
  static final RegExp _avatarExt = RegExp(r'\.[a-zA-Z0-9]{1,8}$');
  static final _historyDecoder = utf8.decoder.fuse(json.decoder);

  static String? _cachedStorageDir;
  static Future<String?>? _resolvingStorageDir;
  static Future<LunaChatHistorySnapshot?>? _reader;
  static bool _historyReadFailed = false;
  static Future<bool>? _writer;
  static LunaChatHistorySnapshot? _pendingSnapshot;
  static bool _discardBackup = false;
  static Future<void>? _mediaOperations;

  /// Test-only storage root override so unit/widget tests can verify real
  /// disk roundtrip persistence & deletion cleanly in a temporary directory.
  @visibleForTesting
  static String? storageDirOverride;

  @visibleForTesting
  static void resetForTest() {
    storageDirOverride = null;
    _cachedStorageDir = null;
    _resolvingStorageDir = null;
    _reader = null;
    _historyReadFailed = false;
    _writer = null;
    _pendingSnapshot = null;
    _discardBackup = false;
    _mediaOperations = null;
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
  }) {
    final cleanSource = sourcePath.trim();
    if (cleanSource.isEmpty) return Future<String>.value('');
    return _queueMediaOperation(
      () => _persistCharacterAvatar(cardId, cleanSource),
    );
  }

  static Future<String> _persistCharacterAvatar(
    String cardId,
    String sourcePath,
  ) async {
    final String? storageDir = await _resolveStorageDir();
    if (storageDir == null) return sourcePath;
    final Directory dir = _avatarsDir(storageDir);
    try {
      await dir.create(recursive: true);
    } catch (_) {
      return sourcePath;
    }
    final String prefix = '${dir.path}${Platform.pathSeparator}';
    if (sourcePath.startsWith(prefix)) return sourcePath;
    final File src = File(sourcePath);
    if (!await src.exists()) return sourcePath;
    final String ext =
        _avatarExt.firstMatch(sourcePath)?.group(0)?.toLowerCase() ?? '.jpg';
    final String fileName =
        '${_sanitizeSegment(cardId)}_${DateTime.now().microsecondsSinceEpoch}$ext';
    final File dest = File('$prefix$fileName');
    await src.copy(dest.path);
    return dest.path;
  }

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

    final Map<String, List<LunaConversationSummary>> byCard = {};
    for (final conv in snapshot.conversations) {
      final String cardId = conv.characterCardIdOr(defaultCardId);
      (byCard[cardId] ??= <LunaConversationSummary>[]).add(conv);
    }

    var changed = false;
    var nextConvSeq = snapshot.conversationSeq;
    var nextMsgSeq = snapshot.messageSeq;
    final List<LunaConversationSummary> consolidatedConvs = [];
    final Map<String, List<LunaChatMessage>> consolidatedMsgs = {};
    final Map<String, List<String>> mergedSourcesByTarget = {};
    final Map<String, String> remappedConvId = {};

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
        final normalized =
            only.characterCardId != cardId || only.isArchived
            ? only.copyWith(characterCardId: cardId, isArchived: false)
            : only;
        if (normalized != only) changed = true;
        consolidatedConvs.add(normalized);
        consolidatedMsgs[normalized.id] =
            snapshot.messagesByConversation[only.id] ??
            const <LunaChatMessage>[];
        remappedConvId[only.id] = normalized.id;
        continue;
      }

      changed = true;
      final List<({LunaConversationSummary conv, int origIndex})> indexed = [
        for (var i = 0; i < group.length; i++) (conv: group[i], origIndex: i),
      ];
      indexed.sort((a, b) {
        final ta = earliestMessageTime(a.conv.id);
        final tb = earliestMessageTime(b.conv.id);
        if (ta != null && tb != null && ta != tb) return ta.compareTo(tb);
        if (ta != null && tb == null) return -1;
        if (ta == null && tb != null) return 1;
        final sa = convOrderSeq(a.conv.id);
        final sb = convOrderSeq(b.conv.id);
        if (sa != sb) return sa.compareTo(sb);
        // Newer conversations were inserted at index 0, so reverse original order.
        return b.origIndex.compareTo(a.origIndex);
      });

      final String mergedId = 'chat_${++nextConvSeq}';
      final bool isPinned = group.any((c) => c.isPinned);
      final List<LunaChatMessage> mergedMessages = [];
      final Set<String> usedMessageIds = {};
      final List<String> sourceIds = [];

      for (final item in indexed) {
        sourceIds.add(item.conv.id);
        remappedConvId[item.conv.id] = mergedId;
        final msgs =
            snapshot.messagesByConversation[item.conv.id] ??
            const <LunaChatMessage>[];
        final Map<String, String> localIdRemap = {};
        for (final msg in msgs) {
          var targetId = msg.id;
          if (!usedMessageIds.add(targetId)) {
            targetId = 'msg_${++nextMsgSeq}';
            usedMessageIds.add(targetId);
            localIdRemap[msg.id] = targetId;
          }
          final String? rawReplyTo = msg.replyToMessageId;
          final String? nextReplyTo = rawReplyTo == null
              ? null
              : (localIdRemap[rawReplyTo] ?? rawReplyTo);
          if (targetId == msg.id && nextReplyTo == msg.replyToMessageId) {
            mergedMessages.add(msg);
          } else {
            mergedMessages.add(
              LunaChatMessage(
                id: targetId,
                sender: msg.sender,
                text: msg.text,
                photos: msg.photos,
                reactionEmoji: msg.reactionEmoji,
                sentAtMs: msg.sentAtMs,
                sentAtOffsetMinutes: msg.sentAtOffsetMinutes,
                localDate: msg.localDate,
                recall: msg.recall,
                replyToMessageId: nextReplyTo,
                replyGroupId: msg.replyGroupId,
                interjectedDuringReplyId: msg.interjectedDuringReplyId,
                replyTurnId: msg.replyTurnId,
                replyState: msg.replyState,
                replyDeferred: msg.replyDeferred,
              ),
            );
          }
        }
      }

      final newestConv = indexed.last.conv;
      consolidatedConvs.add(
        LunaConversationSummary(
          id: mergedId,
          title: newestConv.title,
          characterCardId: cardId,
          isPinned: isPinned,
          isArchived: false,
        ),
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

    return LunaChatMergeResult(
      snapshot: LunaChatHistorySnapshot(
        conversations: List<LunaConversationSummary>.unmodifiable(
          consolidatedConvs,
        ),
        messagesByConversation: Map<String, List<LunaChatMessage>>.unmodifiable(
          consolidatedMsgs,
        ),
        activeConversationId: nextActive,
        conversationSeq: nextConvSeq,
        messageSeq: nextMsgSeq,
        sentComposerDrafts: snapshot.sentComposerDrafts,
      ),
      changed: changed,
      mergedSourceIdsByTarget: Map<String, List<String>>.unmodifiable(
        mergedSourcesByTarget,
      ),
    );
  }

  /// Copies media owned by legacy conversations folded during consolidation
  /// into the merged conversation's media directory and returns an updated
  /// snapshot pointing to the copied paths.
  static Future<LunaChatHistorySnapshot> migrateMergedConversationMedia(
    LunaChatMergeResult merged,
  ) async {
    if (merged.mergedSourceIdsByTarget.isEmpty) return merged.snapshot;
    final String? storageDir = await _resolveStorageDir();
    if (storageDir == null) return merged.snapshot;

    final Map<String, List<LunaChatMessage>> updatedMsgs = Map.of(
      merged.snapshot.messagesByConversation,
    );
    var anyUpdated = false;
    for (final targetId in merged.mergedSourceIdsByTarget.keys) {
      final msgs = updatedMsgs[targetId];
      if (msgs == null || msgs.isEmpty) continue;
      final List<LunaChatMessage> nextList = [];
      var listChanged = false;
      for (final msg in msgs) {
        if (msg.photos.isEmpty) {
          nextList.add(msg);
          continue;
        }
        final copied = await persistConversationPhotos(
          conversationId: targetId,
          photos: msg.photos,
        );
        if (!listEquals(copied, msg.photos)) {
          listChanged = true;
          nextList.add(msg.copyWith(photos: copied));
        } else {
          nextList.add(msg);
        }
      }
      if (listChanged) {
        anyUpdated = true;
        updatedMsgs[targetId] = List<LunaChatMessage>.unmodifiable(nextList);
      }
    }
    if (!anyUpdated) return merged.snapshot;
    return LunaChatHistorySnapshot(
      conversations: merged.snapshot.conversations,
      messagesByConversation: Map<String, List<LunaChatMessage>>.unmodifiable(
        updatedMsgs,
      ),
      activeConversationId: merged.snapshot.activeConversationId,
      conversationSeq: merged.snapshot.conversationSeq,
      messageSeq: merged.snapshot.messageSeq,
      sentComposerDrafts: merged.snapshot.sentComposerDrafts,
    );
  }

  /// Removes legacy per-conversation media directories after a consolidated
  /// snapshot has been durably committed to disk.
  static Future<void> cleanupMergedConversationMedia(
    Iterable<String> legacyConversationIds,
  ) async {
    for (final legacyId in legacyConversationIds) {
      await deleteConversationMedia(legacyId);
    }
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
    if (storageDir == null) return photos;

    final Directory mediaDir = _conversationMediaDir(
      storageDir,
      conversationId,
    );
    try {
      await mediaDir.create(recursive: true);
    } catch (_) {
      return photos;
    }

    final String mediaDirPrefix = '${mediaDir.path}${Platform.pathSeparator}';
    final List<LunaPickedPhoto> result = <LunaPickedPhoto>[];
    for (int i = 0; i < photos.length; i++) {
      final LunaPickedPhoto photo = photos[i];
      if (photo.path.isEmpty || photo.path.startsWith(mediaDirPrefix)) {
        result.add(photo);
        continue;
      }
      try {
        final File src = File(photo.path);
        final String leaf = _sanitizeSegment(
          photo.path.split(_pathSeparator).last,
        );
        final String uniqueName =
            '${DateTime.now().microsecondsSinceEpoch}_${i}_$leaf';
        final File dest = File('$mediaDirPrefix$uniqueName');
        await src.copy(dest.path);
        result.add(LunaPickedPhoto(path: dest.path, name: photo.name));
      } on FileSystemException {
        result.add(photo);
      }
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

  static Future<LunaChatHistorySnapshot?> _loadWhenIdle() async {
    final Future<bool>? writer = _writer;
    if (writer != null) await writer;
    try {
      final String? storageDir = await _resolveStorageDir();
      final snapshot = storageDir == null
          ? null
          : await _readHistoryInBackground(storageDir);
      _historyReadFailed = false;
      return snapshot;
    } catch (_) {
      _historyReadFailed = true;
      _pendingSnapshot = null;
      _discardBackup = false;
      rethrow;
    }
  }

  static Future<LunaChatHistorySnapshot?> _readHistoryInBackground(
    String storageDir,
  ) => Isolate.run(
    () => _readHistorySync(storageDir),
    debugName: 'Luna history reader',
  );

  static LunaChatHistorySnapshot? _readHistorySync(String storageDir) {
    final File primary = _historyFile(storageDir);
    final File backup = File('${primary.path}.bak');
    var damaged = false;
    try {
      final snapshot = _readSnapshotSync(primary);
      if (snapshot != null) return snapshot;
    } on FormatException {
      damaged = true;
    }

    final restored = _readSnapshotSync(backup);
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

  static LunaChatHistorySnapshot? _readSnapshotSync(File file) {
    final List<int> raw;
    try {
      raw = file.readAsBytesSync();
    } on FileSystemException catch (error) {
      final code = error.osError?.errorCode;
      if (code == 2 || (Platform.isWindows && code == 3)) return null;
      rethrow;
    }
    try {
      final decoded = _historyDecoder.convert(raw);
      if (decoded is! Map<String, dynamic> || decoded['version'] is! int) {
        throw const FormatException('Invalid chat history structure.');
      }
      if (decoded['version'] != _schemaVersion) {
        throw UnsupportedError('Unsupported chat history version.');
      }
      if (decoded['conversations'] is! List ||
          decoded['messagesByConversation'] is! Map) {
        throw const FormatException('Invalid chat history structure.');
      }
      return _decodeSnapshot(decoded);
    } on FormatException {
      throw const FormatException('Invalid chat history.');
    } on TypeError {
      throw const FormatException('Invalid chat history fields.');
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
          await _writeHistoryInBackground(storageDir, snapshot, discardBackup);
        } catch (error) {
          _logWriteFailure(error);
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

  static Future<void> _writeHistoryInBackground(
    String storageDir,
    LunaChatHistorySnapshot snapshot,
    bool discardBackup,
  ) => Isolate.run(
    () => _writeAtomicSync(storageDir, snapshot, discardBackup),
    debugName: 'Luna history writer',
  );

  static void _writeAtomicSync(
    String storageDir,
    LunaChatHistorySnapshot snapshot,
    bool discardBackup,
  ) {
    final File target = _historyFile(storageDir);
    final File tmp = File('${target.path}.tmp');
    final File backup = File('${target.path}.bak');
    final File backupTmp = File('${target.path}.bak.tmp');

    try {
      target.parent.createSync(recursive: true);
      final file = tmp.openSync(mode: FileMode.write);
      try {
        JsonUtf8Encoder(
          null,
          _encodeHistoryValue,
          64 * 1024,
        ).startChunkedConversion(_HistoryFileSink(file)).add(snapshot);
        file.flushSync();
      } finally {
        file.closeSync();
      }
      if (!discardBackup && target.existsSync()) {
        // Stage and promote the backup first so the primary file never
        // disappears in the gap between two renames.
        target.copySync(backupTmp.path);
        backupTmp.renameSync(backup.path);
      }
      tmp.renameSync(target.path);
      if (discardBackup && backup.existsSync()) {
        // A recovery copy must never reintroduce a deleted conversation.
        backup.deleteSync();
      }
    } catch (_) {
      for (final File orphan in <File>[tmp, backupTmp]) {
        try {
          if (orphan.existsSync()) orphan.deleteSync();
        } on FileSystemException {
          // The reader ignores temporary files left by a failed write.
        }
      }
      rethrow;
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
        for (final LunaChatMessage message in deletedMessages) {
          for (final LunaPickedPhoto photo in message.photos) {
            if (photo.path.isEmpty) continue;
            try {
              final File file = File(photo.path);
              if (!await file.exists()) continue;
              final String resolved = await file.resolveSymbolicLinks();
              if (resolved.startsWith(rootPrefix)) {
                await file.delete();
              }
            } on FileSystemException {
              // Ignore already-deleted files.
            }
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
    LunaChatHistorySnapshot snapshot => {
      'version': _schemaVersion,
      'activeConversationId': snapshot.activeConversationId,
      'conversationSeq': snapshot.conversationSeq,
      'messageSeq': snapshot.messageSeq,
      if (snapshot.sentComposerDrafts.isNotEmpty)
        'sentComposerDrafts': snapshot.sentComposerDrafts,
      'conversations': snapshot.conversations,
      'messagesByConversation': snapshot.messagesByConversation,
    },
    LunaConversationSummary c => {
      'id': c.id,
      'title': c.title,
      'isPinned': c.isPinned,
      'isArchived': c.isArchived,
      if (c.characterCardId != null) 'characterCardId': c.characterCardId,
    },
    LunaChatMessage m => {
      'id': m.id,
      'sender': m.isUser ? 'user' : 'ai',
      'text': m.text,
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
      if (m.recall case final recall?)
        'recall': {'text': recall.text, 'atMs': recall.atMs},
      if (m.reactionEmoji != null && m.reactionEmoji!.trim().isNotEmpty)
        'reactionEmoji': m.reactionEmoji,
      if (m.photos.isNotEmpty) 'photos': m.photos,
    },
    LunaPickedPhoto p => {'path': p.path, 'name': p.name},
    _ => throw JsonUnsupportedObjectError(value),
  };

  static LunaChatHistorySnapshot _decodeSnapshot(Map<String, dynamic> map) {
    final List<LunaConversationSummary> conversations =
        <LunaConversationSummary>[];
    final Set<String> validIds = <String>{};
    final Object? rawConvs = map['conversations'];
    if (rawConvs is List<Object?>) {
      for (final Object? item in rawConvs) {
        if (item is! Map<Object?, Object?>) continue;
        final String id = (item['id'] as String? ?? '').trim();
        if (id.isEmpty || !validIds.add(id)) continue;
        final String title = (item['title'] as String? ?? '新对话').trim();
        final Object? characterCardId = item['characterCardId'];
        conversations.add(
          LunaConversationSummary(
            id: id,
            title: title.isEmpty ? '新对话' : title,
            isPinned: item['isPinned'] == true,
            isArchived: item['isArchived'] == true,
            characterCardId: characterCardId is String ? characterCardId : null,
          ),
        );
      }
    }

    int maxConvSeq = (map['conversationSeq'] as num?)?.toInt() ?? 0;
    int maxMsgSeq = (map['messageSeq'] as num?)?.toInt() ?? 0;
    for (final LunaConversationSummary c in conversations) {
      final int? n = _extractTrailingInt(c.id, 'chat_');
      if (n != null && n > maxConvSeq) maxConvSeq = n;
    }

    final Map<String, List<LunaChatMessage>> messagesByConv =
        <String, List<LunaChatMessage>>{};
    final Object? rawMsgs = map['messagesByConversation'];
    if (rawMsgs is Map<Object?, Object?>) {
      rawMsgs.forEach((Object? key, Object? value) {
        if (key is! String || !validIds.contains(key)) return;
        if (value is! List<Object?>) return;
        final List<LunaChatMessage> parsed = <LunaChatMessage>[];
        for (final Object? entry in value) {
          if (entry is! Map<Object?, Object?>) continue;
          final String id = (entry['id'] as String? ?? '').trim();
          if (id.isEmpty) continue;
          final int? seq = _extractTrailingInt(id, 'msg_');
          if (seq != null && seq > maxMsgSeq) maxMsgSeq = seq;

          final String senderStr = (entry['sender'] as String? ?? 'user')
              .toLowerCase();
          final LunaMessageSender sender = senderStr == 'ai'
              ? LunaMessageSender.ai
              : LunaMessageSender.user;
          final String rawText = entry['text'] as String? ?? '';
          final String text = sender == LunaMessageSender.ai
              ? LunaDirectiveSanitizer.restoreAssistantText(rawText)
              : rawText;
          final reaction = (entry['reactionEmoji'] as String?)?.trim();
          final photos = _decodePhotos(entry['photos']);

          final rawSentAt = entry['sentAtMs'];
          final sentAtMs =
              rawSentAt is int &&
                  rawSentAt >= 0 &&
                  rawSentAt <= 8_640_000_000_000_000
              ? rawSentAt
              : null;
          final offset = entry['sentAtOffsetMinutes'];
          final localDate = entry['localDate'];
          final replyTo = entry['replyToMessageId'];
          final rawTurnId = entry['replyTurnId'];
          final turnId = rawTurnId is String && rawTurnId.isNotEmpty
              ? rawTurnId
              : null;
          final rawGroupId = entry['replyGroupId'];
          final interjectedDuringReplyId = entry['interjectedDuringReplyId'];
          final groupId = rawGroupId is String && rawGroupId.isNotEmpty
              ? rawGroupId
              : null;
          // No user attempt is in flight after a restart. Keep its durable
          // retry group, including snapshots that only stored replyTurnId.
          final replyState =
              sender == LunaMessageSender.user &&
                  (groupId != null || turnId != null)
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
            if (replyGroupId == null &&
                sentAtMs != null &&
                seq != null &&
                parsed.isNotEmpty) {
              final previous = parsed.last;
              if (_extractTrailingInt(previous.id, 'msg_') == seq - 1) {
                replyGroupId = previous.isUser
                    ? previous.id
                    : previous.replyGroupId;
              }
            }
          }
          ({String text, int atMs})? recall;
          if (sender == LunaMessageSender.ai && photos.isEmpty) {
            if (entry['recall']
                case {'text': final String text, 'atMs': final int atMs}
                when text.trim().isNotEmpty && atMs >= 0) {
              recall = (
                text: LunaDirectiveSanitizer.restoreAssistantText(text),
                atMs: atMs,
              );
            }
          }
          parsed.add(
            LunaChatMessage(
              id: id,
              sender: sender,
              text: recall == null ? text : '',
              sentAtMs: sentAtMs,
              sentAtOffsetMinutes:
                  offset is int &&
                      offset > -Duration.minutesPerDay &&
                      offset < Duration.minutesPerDay
                  ? offset
                  : null,
              localDate: localDate is String ? localDate : null,
              recall: recall,
              replyToMessageId:
                  replyTo is String && replyTo.isNotEmpty && replyTo != id
                  ? replyTo
                  : null,
              photos: photos,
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
            ),
          );
        }
        messagesByConv[key] = List<LunaChatMessage>.unmodifiable(parsed);
      });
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
      sentComposerDrafts: {
        if (sentDrafts is Map<Object?, Object?>)
          for (final MapEntry(:key, :value) in sentDrafts.entries)
            if (key is String && value is int && value > 0) key: value,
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

class _HistoryFileSink extends ByteConversionSink {
  _HistoryFileSink(this.file);

  final RandomAccessFile file;

  @override
  void add(List<int> chunk) => file.writeFromSync(chunk);

  @override
  void addSlice(List<int> chunk, int start, int end, bool isLast) =>
      file.writeFromSync(chunk, start, end);

  @override
  void close() {}
}
