import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/foundation.dart' show ValueNotifier;
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show PlatformInt64, PlatformInt64Util;
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/chat_completion.dart' show ChatImageInput;
import 'package:luna/src/rust/api/group_chat.dart' as rust;
import 'package:luna/src/rust/api/image_generation.dart';
import 'package:luna/src/rust/api/proactive.dart' as proactive;

export 'package:luna/src/rust/api/group_chat.dart'
    show
        GroupDetailsDto,
        GroupMemberDto,
        GroupMemberInput,
        GroupMessageDto,
        GroupMutationDto,
        GroupPreparedReplyDto,
        GroupReactionDto,
        GroupReplyImageDto,
        GroupReplyResultDto,
        GroupReplyStatus,
        GroupReplyWave,
        GroupScheduledTurnDto,
        GroupSpeakerPlanDto,
        GroupSummaryDto,
        GroupTurnMode,
        GroupTurnPlanDto,
        GroupUnreadDto,
        GroupUserMessageInput;
export 'package:luna/src/rust/api/proactive.dart' show ProactiveGroupConfigDto;

/// Native group storage and scheduling with a local message snapshot for Flutter.
abstract final class LunaGroupBridge {
  static const _pageSize = 200;
  static final _snapshotOperations = <String, Future<void>>{};

  static Future<rust.GroupDetailsDto> create({
    required String name,
    String announcement = '',
    required List<rust.GroupMemberInput> members,
  }) => _withRust(
    () => rust.createChatGroup(
      name: name,
      announcement: announcement,
      members: members,
    ),
  );

  static Future<rust.GroupDetailsDto> update(
    String groupId, {
    required String name,
    required String announcement,
  }) => _withRust(
    () => rust.updateChatGroup(
      groupId: groupId,
      name: name,
      announcement: announcement,
    ),
  );

  static Future<rust.GroupDetailsDto> addMember(
    String groupId,
    rust.GroupMemberInput member,
  ) => _withRust(
    () => rust.addChatGroupMember(groupId: groupId, member: member),
  );

  static Future<rust.GroupDetailsDto> removeMember(
    String groupId,
    String cardId,
  ) => _withRust(
    () => rust.removeChatGroupMember(groupId: groupId, cardId: cardId),
  );

  static Future<rust.GroupDetailsDto> setUserNickname(
    String groupId,
    String nickname,
  ) => _withRust(
    () => rust.setGroupUserNickname(groupId: groupId, nickname: nickname),
  );

  static Future<rust.GroupMutationDto> updateWithEvent(
    String groupId, {
    required String name,
    required String announcement,
    required int localOffsetMinutes,
  }) => _withEventWrite(
    groupId,
    () => rust.updateChatGroupWithEvent(
      groupId: groupId,
      name: name,
      announcement: announcement,
      localOffsetMinutes: localOffsetMinutes,
    ),
  );

  static Future<rust.GroupMutationDto> addMembersWithEvent(
    String groupId,
    List<rust.GroupMemberInput> members, {
    required int localOffsetMinutes,
  }) => _withEventWrite(
    groupId,
    () => rust.addChatGroupMembersWithEvent(
      groupId: groupId,
      members: members,
      localOffsetMinutes: localOffsetMinutes,
    ),
  );

  static Future<rust.GroupMutationDto> removeMembersWithEvent(
    String groupId,
    List<String> cardIds, {
    required int localOffsetMinutes,
  }) => _withEventWrite(
    groupId,
    () => rust.removeChatGroupMembersWithEvent(
      groupId: groupId,
      cardIds: cardIds,
      localOffsetMinutes: localOffsetMinutes,
    ),
  );

  static Future<rust.GroupMessageDto> patMember(
    String groupId,
    String cardId, {
    required int localOffsetMinutes,
  }) => _withEventWrite(
    groupId,
    () => rust.patGroupMember(
      groupId: groupId,
      cardId: cardId,
      localOffsetMinutes: localOffsetMinutes,
    ),
  );

  static Future<List<rust.GroupSummaryDto>> list() =>
      _withRust(rust.listChatGroups);

  static Future<rust.GroupDetailsDto> details(String groupId) =>
      _withRust(() => rust.loadChatGroup(groupId: groupId));

  static Future<rust.GroupDetailsDto?> findDetails(String groupId) async {
    if (!(await list()).any((group) => group.groupId == groupId)) return null;
    return details(groupId);
  }

  static final enabledProactiveGroups = ValueNotifier<Set<String>?>(null);

  static Future<void> loadProactiveGroups(DateTime now) async {
    final before = enabledProactiveGroups.value;
    final configs = await _withRust(
      () => proactive.listProactiveGroupConfigs(
        nowMs: PlatformInt64Util.from(now.millisecondsSinceEpoch),
        localOffsetMinutes: now.timeZoneOffset.inMinutes,
      ),
    );
    // A switch or deletion committed while this snapshot was loading wins.
    if (identical(before, enabledProactiveGroups.value)) {
      enabledProactiveGroups.value = {
        for (final config in configs)
          if (config.enabled) config.groupId,
      };
    }
  }

  static void _updateProactiveGroup(String id, bool enabled) {
    final current = enabledProactiveGroups.value;
    if (current == null) return;
    enabledProactiveGroups.value = enabled
        ? {...current, id}
        : current.difference({id});
  }

  static Future<proactive.ProactiveGroupConfigDto> proactiveConfig(
    String groupId,
    DateTime now,
  ) => _withRust(
    () => proactive.loadProactiveGroupConfig(
      groupId: groupId,
      nowMs: PlatformInt64Util.from(now.millisecondsSinceEpoch),
      localOffsetMinutes: now.timeZoneOffset.inMinutes,
    ),
  );

  static Future<proactive.ProactiveGroupConfigDto> setProactiveEnabled(
    String groupId,
    bool enabled,
    DateTime now,
  ) async {
    final saved = await _withRust(
      () => proactive.setGroupProactiveEnabled(
        groupId: groupId,
        enabled: enabled,
        nowMs: PlatformInt64Util.from(now.millisecondsSinceEpoch),
        localOffsetMinutes: now.timeZoneOffset.inMinutes,
      ),
    );
    _updateProactiveGroup(groupId, saved.enabled);
    return saved;
  }

  static Future<proactive.ProactiveGroupConfigDto> recordProactiveActivity(
    String groupId,
    DateTime now,
  ) => _withRust(
    () => proactive.recordGroupProactiveActivity(
      groupId: groupId,
      nowMs: PlatformInt64Util.from(now.millisecondsSinceEpoch),
      localOffsetMinutes: now.timeZoneOffset.inMinutes,
    ),
  );

  static Future<rust.GroupUnreadDto> unread(
    String groupId,
    String? readThrough,
  ) => _withRust(
    () => rust.loadGroupUnread(
      groupId: groupId,
      readThroughMessageId: readThrough,
    ),
  );

  static Future<void> clearHistory(String groupId) =>
      _clear(groupId, () => rust.clearChatGroupHistory(groupId: groupId));

  static Future<void> delete(String groupId) async {
    await _clear(groupId, () => rust.deleteChatGroup(groupId: groupId));
    _updateProactiveGroup(groupId, false);
  }

  static Future<void> observeMemory(String groupId, {required bool flush}) =>
      _withRust(() => rust.observeGroupMemory(groupId: groupId, flush: flush));

  /// Returns each page in send order, with the first position as the next cursor.
  static Future<List<rust.GroupMessageDto>> listMessages(
    String groupId, {
    int? beforePosition,
    int limit = 80,
  }) => _withRust(
    () => rust.listGroupMessages(
      groupId: groupId,
      beforePosition: beforePosition == null
          ? null
          : PlatformInt64Util.from(beforePosition),
      limit: limit,
    ),
  );

  static Future<List<rust.GroupMessageDto>> searchMessages(
    String groupId,
    String query, {
    String? senderCardId,
    int limit = 40,
  }) => _withRust(
    () => rust.searchGroupMessagesFiltered(
      groupId: groupId,
      query: query,
      senderCardId: senderCardId,
      limit: limit,
    ),
  );

  static Future<rust.GroupTurnPlanDto> planTurn(
    String groupId,
    rust.GroupUserMessageInput message,
  ) => _withRust(() => rust.planGroupTurn(groupId: groupId, message: message));

  /// Commits the user's bubble without waiting for the director. Photo files
  /// are already recoverable by message ID when SQLite accepts the message.
  static Future<({rust.GroupMessageDto row, LunaChatMessage message})>
  appendMessage(
    String groupId,
    rust.GroupUserMessageInput input,
    List<LunaPickedPhoto> photos, {
    Uint8List? voice,
  }) => _withSnapshot(
    groupId,
    () => _withRust(() async {
      final List<LunaPickedPhoto> local;
      final rust.GroupMessageDto row;
      final path = voice == null
          ? null
          : LunaChatStorage.voicePath(groupId, input.messageId, group: true);
      try {
        if (path != null) await LunaChatStorage.saveVoice(path, voice!);
        local = await LunaChatStorage.persistGroupPhotos(
          groupId,
          photos,
          messageId: input.messageId,
        );
        row = await rust.appendGroupUserMessage(
          groupId: groupId,
          message: input,
        );
      } catch (_) {
        if (photos.isNotEmpty || voice != null) {
          await LunaChatStorage.discardGroupMedia(groupId, input.messageId);
        }
        rethrow;
      }
      return (
        row: row,
        message: toChatMessage(row, localPhotos: local, voice: path),
      );
    }),
  );

  static Future<rust.GroupTurnPlanDto?> loadActivePlan(String groupId) =>
      _withRust(() => rust.loadActiveGroupPlan(groupId: groupId));

  static Future<rust.GroupMessageDto?> loadPendingTrigger(String groupId) =>
      _withRust(() => rust.loadPendingGroupTrigger(groupId: groupId));

  static Future<rust.GroupScheduledTurnDto> scheduleTurn(
    String groupId, {
    required String userMessageId,
    required List<String> mergedUserMessageIds,
    bool interruptedMidWave = false,
    required int requestId,
  }) => _withRust(
    () => rust.scheduleGroupTurn(
      groupId: groupId,
      userMessageId: userMessageId,
      mergedUserMessageIds: mergedUserMessageIds,
      interruptedMidWave: interruptedMidWave,
      requestId: requestId,
    ),
  );

  static Future<rust.GroupPreparedReplyDto> prepareFollowupReply({
    required String groupId,
    required String turnId,
    required String cardId,
    required int requestId,
  }) => _withRust(
    () => rust.prepareGroupFollowup(
      groupId: groupId,
      turnId: turnId,
      cardId: cardId,
      requestId: requestId,
    ),
  );

  static Future<rust.GroupPreparedReplyDto> prepareReply({
    required String groupId,
    required String turnId,
    required String cardId,
    required List<ChatImageInput> currentPhotos,
    required int requestId,
  }) => _withRust(
    () => rust.prepareGroupReply(
      groupId: groupId,
      turnId: turnId,
      cardId: cardId,
      currentPhotos: currentPhotos,
      requestId: requestId,
    ),
  );

  static Future<GeneratedImageResultDto?> generateImage({
    required String cardId,
    required rust.GroupReplyImageDto image,
    required ChatImageInput? referenceImage,
    required int requestId,
  }) => _withRust(
    () => generateLunaImageCancellable(
      cardId: cardId,
      prompt: image.directive.prompt,
      isGif: image.directive.isGif,
      referenceImage: referenceImage,
      requestId: requestId,
    ),
  );

  static Future<
    ({
      rust.GroupReplyResultDto reply,
      List<LunaPickedPhoto> photos,
      bool archiveFailed,
      String? voicePath,
    })
  >
  deliverReply({
    required String groupId,
    required String turnId,
    required String cardId,
    required int messageIndex,
    required int requestId,
    bool graceful = false,
    ({String messageId, Uint8List bytes})? voice,
    ({String messageId, LunaPickedPhoto photo})? image,
  }) {
    Future<rust.GroupReplyResultDto> deliver({required bool imageSaved}) =>
        rust.deliverGroupReply(
          groupId: groupId,
          turnId: turnId,
          cardId: cardId,
          messageIndex: messageIndex,
          imageSaved: imageSaved,
          graceful: graceful,
          requestId: requestId,
        );
    final id = image?.messageId ?? voice?.messageId;
    if (id == null) {
      return _withRust(
        () async => (
          reply: await deliver(imageSaved: false),
          photos: const <LunaPickedPhoto>[],
          archiveFailed: false,
          voicePath: null,
        ),
      );
    }
    return _withSnapshot(
      groupId,
      () => _withRust(() async {
        List<LunaPickedPhoto> saved = const [];
        String? voicePath;
        try {
          if (image != null) {
            saved = await LunaChatStorage.persistGroupPhotos(groupId, [
              image.photo,
            ], messageId: id);
          } else if (voice != null) {
            voicePath = LunaChatStorage.voicePath(groupId, id, group: true);
            await LunaChatStorage.saveVoice(voicePath, voice.bytes);
          }
        } on FileSystemException {
          await LunaChatStorage.discardGroupMedia(groupId, id);
          return (
            reply: await deliver(imageSaved: false),
            photos: const <LunaPickedPhoto>[],
            archiveFailed: true,
            voicePath: null,
          );
        }
        var committed = false;
        try {
          final reply = await deliver(imageSaved: image != null);
          committed = reply.messages.any((row) => row.messageId == id);
          return (
            reply: reply,
            voicePath: committed ? voicePath : null,
            photos: committed ? saved : const <LunaPickedPhoto>[],
            archiveFailed: false,
          );
        } finally {
          if (!committed) {
            await LunaChatStorage.discardGroupMedia(groupId, id);
          }
        }
      }),
    );
  }

  static Future<rust.GroupReplyResultDto> generateReply({
    required String groupId,
    required String turnId,
    required String cardId,
    List<ChatImageInput> currentPhotos = const [],
  }) => _withRust(
    () => rust.generateGroupReply(
      groupId: groupId,
      turnId: turnId,
      cardId: cardId,
      currentPhotos: currentPhotos,
    ),
  );

  static Future<rust.GroupMessageDto?> applyReaction({
    required String groupId,
    required String turnId,
    required rust.GroupReactionDto reaction,
    required int requestId,
  }) => _withRust(
    () => rust.applyGroupReaction(
      groupId: groupId,
      turnId: turnId,
      reaction: reaction,
      requestId: requestId,
    ),
  );

  static Future<rust.GroupSpeakerPlanDto?> nextMentionSpeaker(
    String groupId,
    String turnId,
    String cardId, {
    required int requestId,
  }) => _withRust(
    () => rust.nextGroupMentionSpeaker(
      groupId: groupId,
      turnId: turnId,
      cardId: cardId,
      requestId: requestId,
    ),
  );

  static LunaConversationSummary toConversationSummary(
    rust.GroupSummaryDto group,
  ) => LunaConversationSummary(
    id: group.groupId,
    title: group.name,
    groupId: group.groupId,
  );

  static LunaChatMessage toChatMessage(
    rust.GroupMessageDto message, {
    List<LunaPickedPhoto> localPhotos = const [],
    String? voice,
  }) => LunaChatMessage(
    voicePath: message.recalled ? null : voice,
    id: message.messageId,
    sender: message.senderCardId == null
        ? LunaMessageSender.user
        : LunaMessageSender.ai,
    senderCardId: message.senderCardId,
    senderName: message.senderName,
    text: message.recalled ? '' : message.content,
    isSystemEvent: message.isSystemEvent,
    groupPosition: message.position.toInt(),
    photos: message.recalled
        ? const []
        : List.unmodifiable(localPhotos.take(message.photoCount)),
    sticker: switch (message.sticker) {
      final media? when !message.recalled => LunaStickerAttachment.fromMedia(
        media,
      ),
      _ => null,
    },
    mentionedCardIds: List.unmodifiable(message.mentionedCardIds),
    isMentionAll: message.isMentionAll,
    mentionsUser: message.mentionsUser,
    groupMentionRanges: List.unmodifiable([
      if (!message.recalled)
        for (final tag in message.mentionTags ?? const <rust.GroupMentionDto>[])
          (start: tag.start, end: tag.end, cardId: tag.cardId),
    ]),
    groupReactions: Map.unmodifiable({
      for (final reaction in message.reactions) reaction.cardId: reaction.emoji,
    }),
    replyToMessageId: message.replyToMessageId,
    sentAtMs: message.sentAtMs.toInt(),
    sentAtOffsetMinutes: message.localOffsetMinutes,
    localDate: message.localDate,
    groupRecalled: message.recalled,
  );

  static Future<List<LunaChatMessage>> loadCachedMessages(String groupId) =>
      _withSnapshot(groupId, () => LunaChatStorage.loadGroupMessages(groupId));

  static Future<void> saveSnapshot(
    String groupId,
    List<LunaChatMessage>? Function() messages,
  ) => _withSnapshot(groupId, () async {
    if (messages() case final snapshot?) {
      await LunaChatStorage.saveGroupMessages(groupId, snapshot);
    }
  });

  /// Resolve inbox IDs against SQLite so a stale event cannot undo a clear,
  /// a recall, or a newer reaction. User attachments stay in the local archive.
  static Future<void> mergeBackgroundMessages(
    String groupId,
    Set<String> messageIds,
    Future<void> Function(List<rust.GroupMessageDto>, List<LunaChatMessage>)
    onCommitted,
  ) => _withSnapshot(
    groupId,
    () => _withRust(() async {
      final rows = await rust.loadGroupMessagesById(
        groupId: groupId,
        messageIds: messageIds.toList(),
      );
      if (rows.isEmpty) return;
      final saved = await LunaChatStorage.loadGroupMessages(groupId);
      final merged = {for (final message in saved) message.id: message};
      final updates = <LunaChatMessage>[];
      for (final row in rows) {
        final existing = merged[row.messageId];
        var photos = existing?.photos ?? const <LunaPickedPhoto>[];
        if (!row.recalled && photos.length < row.photoCount) {
          photos = await LunaChatStorage.loadGroupPhotos(
            groupId,
            row.messageId,
          );
        }
        final message = toChatMessage(
          row,
          localPhotos: photos,
          voice: existing?.voicePath,
        );
        merged[row.messageId] = message;
        updates.add(message);
      }
      final snapshot = merged.values.toList()
        ..sort(
          (a, b) => (a.groupPosition ?? 0).compareTo(b.groupPosition ?? 0),
        );
      await LunaChatStorage.saveGroupMessages(groupId, snapshot);
      await onCommitted(rows, updates);
    }),
  );

  /// Refreshes the snapshot from SQLite and keeps locally archived photos by ID.
  /// Pass newly picked photos keyed by the user-message ID used to submit them.
  static Future<List<LunaChatMessage>> syncMessages(
    String groupId, {
    Map<String, List<LunaPickedPhoto>> newPhotos = const {},
  }) => _withSnapshot(
    groupId,
    () => _withRust(() async {
      final previouslySaved = await LunaChatStorage.loadGroupMessages(groupId);
      final voices = await LunaChatStorage.groupVoices(groupId);
      final photosById = {
        for (final message in previouslySaved)
          if (message.hasPhotos) message.id: message.photos,
      };
      final messages = <LunaChatMessage>[];
      PlatformInt64? before;
      while (true) {
        final page = await rust.listGroupMessages(
          groupId: groupId,
          beforePosition: before,
          limit: _pageSize,
        );
        for (final row in page.reversed) {
          var photos = photosById[row.messageId] ?? const <LunaPickedPhoto>[];
          final picked = newPhotos[row.messageId];
          if (!row.recalled &&
              picked != null &&
              photos.length < row.photoCount &&
              photos.length < picked.length) {
            photos = await LunaChatStorage.persistGroupPhotos(
              groupId,
              picked.take(row.photoCount).toList(growable: false),
            );
          }
          if (!row.recalled && photos.length < row.photoCount) {
            final archived = await LunaChatStorage.loadGroupPhotos(
              groupId,
              row.messageId,
            );
            if (archived.length > photos.length) photos = archived;
          }
          messages.add(
            toChatMessage(
              row,
              localPhotos: photos,
              voice: voices[row.messageId],
            ),
          );
        }
        if (page.length < _pageSize) break;
        before = page.first.position;
      }
      final ordered = List<LunaChatMessage>.unmodifiable(messages.reversed);
      await LunaChatStorage.saveGroupMessages(groupId, ordered);
      return ordered;
    }),
  );

  static Future<void> _clear(
    String groupId,
    Future<void> Function() clearNative,
  ) => _withSnapshot(
    groupId,
    () => _withRust(() async {
      // Invalidate the cache first so a crash after the SQLite commit cannot
      // resurrect cleared messages. A failed native clear can be resynced.
      await LunaChatStorage.clearGroupMessages(groupId);
      await clearNative();
    }),
  );

  static Future<T> _withEventWrite<T>(
    String groupId,
    Future<T> Function() write,
  ) => _withSnapshot(groupId, () => _withRust(write));

  // Only snapshot I/O and SQLite reads/clears use this queue. Turn planning
  // and reply generation can wait on a provider while a clear proceeds.
  static Future<T> _withSnapshot<T>(String groupId, Future<T> Function() run) {
    final task = (_snapshotOperations[groupId] ?? Future<void>.value()).then(
      (_) => run(),
    );
    late final Future<void> tail;
    void release() {
      if (identical(_snapshotOperations[groupId], tail)) {
        _snapshotOperations.remove(groupId);
      }
    }

    tail = task.then<void>(
      (_) => release(),
      onError: (Object _, StackTrace _) => release(),
    );
    _snapshotOperations[groupId] = tail;
    return task;
  }

  static Future<T> _withRust<T>(Future<T> Function() run) async {
    await LunaRustBridge.ensureInitialized();
    if (!LunaRustBridge.hasMemoryStorage) {
      throw StateError('群聊存储尚未就绪');
    }
    return run();
  }
}
