import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:isolate';

import 'package:flutter/foundation.dart';

import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_secure_vault.dart';
import 'package:luna/widgets/luna_liquid_sidebar.dart';

/// Immutable snapshot of all persisted Luna conversations, messages, reactions,
/// media references, and rolling compaction state.
@immutable
class LunaChatHistorySnapshot {
  const LunaChatHistorySnapshot({
    required this.conversations,
    required this.messagesByConversation,
    required this.rollingSummaryByConversation,
    required this.compactedTailStartByConversation,
    required this.activeConversationId,
    required this.conversationSeq,
    required this.messageSeq,
  });

  final List<LunaConversationSummary> conversations;
  final Map<String, List<LunaChatMessage>> messagesByConversation;
  final Map<String, String> rollingSummaryByConversation;
  final Map<String, int> compactedTailStartByConversation;
  final String? activeConversationId;
  final int conversationSeq;
  final int messageSeq;

  bool get isEmpty => conversations.isEmpty && messagesByConversation.isEmpty;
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
  static const String _historyFileName = 'chat_history.json';

  static String? _cachedStorageDir;
  static Future<LunaChatHistorySnapshot?>? _reader;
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
    _reader = null;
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
    if (_cachedStorageDir != null && _cachedStorageDir!.isNotEmpty) {
      return _cachedStorageDir;
    }
    final String? dir = await LunaSecureVault.getStorageDir();
    if (dir != null && dir.trim().isNotEmpty) {
      _cachedStorageDir = dir.trim();
    }
    return _cachedStorageDir;
  }

  static String _sanitizeSegment(String raw) {
    final String cleaned = raw.replaceAll(RegExp(r'[^a-zA-Z0-9._-]'), '_');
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
    final Future<void>? previous = _mediaOperations;
    final Future<T> result = previous == null
        ? run()
        : previous.then((_) => run());
    late final Future<void> barrier;
    void clear() {
      if (identical(_mediaOperations, barrier)) _mediaOperations = null;
    }

    barrier = result.then<void>(
      (_) => clear(),
      onError: (Object _, StackTrace _) => clear(),
    );
    _mediaOperations = barrier;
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
          photo.path.split(RegExp(r'[/\\]')).last,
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
    final String? storageDir = await _resolveStorageDir();
    if (storageDir == null) return null;
    return _readHistoryInBackground(storageDir);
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
    for (final File candidate in <File>[primary, backup]) {
      try {
        if (!candidate.existsSync()) continue;
        final Object? decoded = jsonDecode(candidate.readAsStringSync());
        if (decoded is Map<String, dynamic> &&
            decoded['version'] == _schemaVersion) {
          final LunaChatHistorySnapshot snapshot = _decodeSnapshot(decoded);
          if (candidate == backup) {
            // Restore the valid primary so a later save does not rotate the
            // corrupt primary over the only usable recovery copy.
            try {
              backup.renameSync(primary.path);
            } on FileSystemException {
              // The valid snapshot is still usable for this launch.
            }
          }
          return snapshot;
        }
      } catch (_) {
        // Try the backup after an interrupted or unreadable primary write.
      }
    }
    return null;
  }

  /// Serializes writes and coalesces queued snapshots into the newest one.
  /// Callers that await this future wait for the queue to drain.
  static Future<bool> save(
    LunaChatHistorySnapshot snapshot, {
    bool discardBackup = false,
  }) {
    if (!Platform.isAndroid && storageDirOverride == null) {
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
        final bool saved = await _writeHistoryInBackground(
          storageDir,
          snapshot,
          discardBackup,
        );
        if (!saved) {
          // Keep the latest state available for an explicit or subsequent save.
          _discardBackup |= discardBackup;
          if (_pendingSnapshot == null) {
            _pendingSnapshot = snapshot;
            return false;
          }
        }
      }
      return true;
    } finally {
      _writer = null;
    }
  }

  static Future<bool> _writeHistoryInBackground(
    String storageDir,
    LunaChatHistorySnapshot snapshot,
    bool discardBackup,
  ) => Isolate.run(
    () => _writeAtomicSync(storageDir, snapshot, discardBackup),
    debugName: 'Luna history writer',
  );

  static bool _writeAtomicSync(
    String storageDir,
    LunaChatHistorySnapshot snapshot,
    bool discardBackup,
  ) {
    final File target = _historyFile(storageDir);
    final File tmp = File('${target.path}.tmp');
    final File backup = File('${target.path}.bak');

    try {
      target.parent.createSync(recursive: true);
      tmp.writeAsStringSync(jsonEncode(_encodeSnapshot(snapshot)), flush: true);
      if (discardBackup) {
        // A recovery copy must never reintroduce a deleted conversation.
        if (backup.existsSync()) backup.deleteSync();
      } else if (target.existsSync()) {
        // Rotate the previous snapshot without copying its contents.
        target.renameSync(backup.path);
      }
      tmp.renameSync(target.path);
      return true;
    } on FileSystemException {
      try {
        if (tmp.existsSync()) tmp.deleteSync();
      } on FileSystemException {
        // The reader ignores a temporary file left by a failed write.
      }
      return false;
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

  static Map<String, Object?> _encodeSnapshot(
    LunaChatHistorySnapshot snapshot,
  ) {
    final Map<String, Object?> messagesJson = <String, Object?>{};
    snapshot.messagesByConversation.forEach((
      String convId,
      List<LunaChatMessage> list,
    ) {
      messagesJson[convId] = list
          .map(
            (LunaChatMessage m) => <String, Object?>{
              'id': m.id,
              'sender': m.isUser ? 'user' : 'ai',
              'text': m.text,
              if (m.reactionEmoji != null && m.reactionEmoji!.trim().isNotEmpty)
                'reactionEmoji': m.reactionEmoji,
              if (m.photos.isNotEmpty)
                'photos': m.photos
                    .map(
                      (LunaPickedPhoto p) => <String, String>{
                        'path': p.path,
                        'name': p.name,
                      },
                    )
                    .toList(growable: false),
            },
          )
          .toList(growable: false);
    });

    return <String, Object?>{
      'version': _schemaVersion,
      'activeConversationId': snapshot.activeConversationId,
      'conversationSeq': snapshot.conversationSeq,
      'messageSeq': snapshot.messageSeq,
      'conversations': snapshot.conversations
          .map(
            (LunaConversationSummary c) => <String, Object?>{
              'id': c.id,
              'title': c.title,
              'isPinned': c.isPinned,
              'isArchived': c.isArchived,
            },
          )
          .toList(growable: false),
      'messagesByConversation': messagesJson,
      'rollingSummaryByConversation': snapshot.rollingSummaryByConversation,
      'compactedTailStartByConversation':
          snapshot.compactedTailStartByConversation,
    };
  }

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
        conversations.add(
          LunaConversationSummary(
            id: id,
            title: title.isEmpty ? '新对话' : title,
            isPinned: item['isPinned'] == true,
            isArchived: item['isArchived'] == true,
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
          final String text = entry['text'] as String? ?? '';
          final String? reactionRaw = entry['reactionEmoji'] as String?;
          final String? reaction =
              (reactionRaw != null && reactionRaw.trim().isNotEmpty)
              ? reactionRaw.trim()
              : null;

          final List<LunaPickedPhoto> photos = <LunaPickedPhoto>[];
          final Object? rawPhotos = entry['photos'];
          if (rawPhotos is List<Object?>) {
            for (final Object? p in rawPhotos) {
              if (p is! Map<Object?, Object?>) continue;
              final String path = (p['path'] as String? ?? '').trim();
              final String name = (p['name'] as String? ?? '').trim();
              if (path.isNotEmpty) {
                photos.add(LunaPickedPhoto(path: path, name: name));
              }
            }
          }

          parsed.add(
            LunaChatMessage(
              id: id,
              sender: sender,
              text: text,
              photos: List<LunaPickedPhoto>.unmodifiable(photos),
              reactionEmoji: reaction,
            ),
          );
        }
        messagesByConv[key] = List<LunaChatMessage>.unmodifiable(parsed);
      });
    }

    final Map<String, String> rollingSummaries = <String, String>{};
    final Object? rawSummaries = map['rollingSummaryByConversation'];
    if (rawSummaries is Map<Object?, Object?>) {
      rawSummaries.forEach((Object? k, Object? v) {
        if (k is String && validIds.contains(k) && v is String) {
          rollingSummaries[k] = v;
        }
      });
    }

    final Map<String, int> tailStarts = <String, int>{};
    final Object? rawTails = map['compactedTailStartByConversation'];
    if (rawTails is Map<Object?, Object?>) {
      rawTails.forEach((Object? k, Object? v) {
        if (k is String && validIds.contains(k) && v is num) {
          tailStarts[k] = v.toInt();
        }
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

    return LunaChatHistorySnapshot(
      conversations: conversations,
      messagesByConversation: messagesByConv,
      rollingSummaryByConversation: rollingSummaries,
      compactedTailStartByConversation: tailStarts,
      activeConversationId: activeId,
      conversationSeq: maxConvSeq,
      messageSeq: maxMsgSeq,
    );
  }

  static int? _extractTrailingInt(String value, String prefix) {
    if (!value.startsWith(prefix)) return null;
    return int.tryParse(value.substring(prefix.length));
  }
}
