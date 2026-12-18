import 'package:flutter/foundation.dart';

import 'package:luna/models/luna_group_mentions.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/src/rust/api/reply_delivery.dart';
import 'package:luna/src/rust/api/stickers.dart';

/// Identifies who authored a message in Luna's conversation feed.
enum LunaMessageSender { user, ai }

enum LunaReplyState { pending, failed }

/// Live reply activity for the open conversation.
enum LunaTopPillStatus { idle, typing }

/// A history-owned copy of the sticker and its static first frame.
@immutable
class LunaStickerAttachment {
  const LunaStickerAttachment({
    required this.filePath,
    required this.thumbPath,
    required this.isAnimated,
    required this.width,
    required this.height,
    this.stickerId,
    this.sha256,
    this.mimeType,
    this.description,
  });

  LunaStickerAttachment.fromMedia(StickerMediaDto media)
    : filePath = media.filePath,
      thumbPath = media.thumbPath,
      isAnimated = media.isAnimated,
      width = media.width,
      height = media.height,
      stickerId = media.stickerId,
      sha256 = media.sha256,
      mimeType = media.mimeType,
      description = media.description;

  final String filePath;
  final String thumbPath;
  final bool isAnimated;
  final int width;
  final int height;
  final String? stickerId;
  final String? sha256;
  final String? mimeType;
  final String? description;

  static final _legacyHash = RegExp(r'(?:^|[/\\])sticker_([a-f0-9]{64})\.');
  String? get contentHash =>
      sha256 ?? _legacyHash.firstMatch(thumbPath)?.group(1);

  StickerMediaDto? get media {
    final hash = contentHash;
    final mime =
        mimeType ??
        switch (filePath.split('.').last.toLowerCase()) {
          'png' => 'image/png',
          'webp' => 'image/webp',
          'gif' => 'image/gif',
          'jpeg' || 'jpg' => 'image/jpeg',
          _ => null,
        };
    if (hash == null || mime == null) return null;
    return StickerMediaDto(
      stickerId: stickerId,
      filePath: filePath,
      thumbPath: thumbPath,
      mimeType: mime,
      isAnimated: isAnimated,
      width: width,
      height: height,
      sha256: hash,
      description: description,
    );
  }

  LunaPickedPhoto get firstFrame =>
      LunaPickedPhoto(path: thumbPath, name: 'sticker.png');
}

/// Payload submitted through the chat composer.
@immutable
class LunaOutgoingMessage {
  const LunaOutgoingMessage({
    required this.text,
    this.photos = const <LunaPickedPhoto>[],
    this.replyToMessageId,
  });

  final String text;
  final List<LunaPickedPhoto> photos;
  final String? replyToMessageId;

  LunaPickedPhoto? get photo => photos.isNotEmpty ? photos.first : null;
}

/// Lightweight immutable in-memory message entry for Luna's conversation feed.
@immutable
class LunaChatMessage {
  const LunaChatMessage({
    required this.id,
    required this.sender,
    this.text = '',
    this.photos = const <LunaPickedPhoto>[],
    this.sticker,
    this.voicePath,
    this.callId,
    this.snapshotIds,
    this.senderCardId,
    this.senderName,
    this.mentionedCardIds = const [],
    this.isMentionAll = false,
    this.mentionsUser = false,
    this.groupMentionRanges = const [],
    this.isSystemEvent = false,
    this.groupPosition,
    this.groupReactions = const {},
    this.groupRecalled = false,
    this.reactionEmoji,
    this.sentAtMs,
    this.sentAtOffsetMinutes,
    this.localDate,
    this.recall,
    this.replyToMessageId,
    this.replyGroupId,
    this.interjectedDuringReplyId,
    this.replyTurnId,
    this.replyState,
    this.replyDeferred = false,
    this.deliveryTiming,
  });

  final String id;
  final LunaMessageSender sender;
  final String text;
  final List<LunaPickedPhoto> photos;
  final LunaStickerAttachment? sticker;

  /// Group history keeps the sender's name even after a card is removed.
  final String? senderCardId;
  final String? voicePath;
  final String? callId;
  // Local references, never a second copy of the conversation or an image.
  final List<String>? snapshotIds;

  final String? senderName;
  final List<String> mentionedCardIds;
  final bool isMentionAll;
  final bool mentionsUser;
  final List<LunaMentionRange> groupMentionRanges;
  final bool isSystemEvent;
  final int? groupPosition;

  /// The latest emoji reaction by each group member, keyed by card ID.
  final Map<String, String> groupReactions;

  /// Groups store recall as a flag without a separate recall timestamp.
  final bool groupRecalled;

  /// Optional native Android emoji reaction added by the AI onto a specific
  /// meaningful user message (e.g. `👍`, `❤️`, `🥰`).
  final String? reactionEmoji;

  /// When the bubble entered the conversation, as Unix milliseconds.
  /// Older messages and undelivered bubbles may have no timestamp.
  final int? sentAtMs;

  /// Local offset at send time, retained when the device changes time zone.
  final int? sentAtOffsetMinutes;
  final String? localDate;
  final ({String text, int atMs})? recall;
  final String? replyToMessageId;

  /// The durable group shared by the messages of a reply turn.
  final String? replyGroupId;

  /// The visible reply still being delivered when this pending send arrived.
  final String? interjectedDuringReplyId;

  /// The attempt shared by pending user messages and their staged reply.
  final String? replyTurnId;
  final LunaReplyState? replyState;
  final bool replyDeferred;
  final ReplyDeliveryTiming? deliveryTiming;

  bool get _canSnapshot =>
      !isRecalled &&
      !replyDeferred &&
      replyState == null &&
      !isSystemEvent &&
      callId == null &&
      voicePath == null &&
      snapshotIds == null &&
      !hasPhotos &&
      !hasSticker &&
      hasText &&
      text.length <= 180;

  // Only the contiguous text exchange before the request. Never cross a
  // missing, withdrawn or non-text row looking for something to include.
  static List<String>? snapshotBefore(List<LunaChatMessage> rows, int owner) {
    if (owner < 2 || owner >= rows.length || !rows[owner].isUser) return null;
    final ids = <String>[];
    for (var i = owner - 1; i >= 0 && ids.length < 4; i--) {
      final source = rows[i];
      if (!source._canSnapshot) break;
      ids.add(source.id);
    }
    if (ids.length < 2) return null;
    return ids.reversed.toList(growable: false);
  }

  List<LunaChatMessage> snapshotRows(
    List<LunaChatMessage> visible,
    Map<String, int> indices,
    int index,
  ) {
    final ids = snapshotIds;
    if (ids == null ||
        ids.length < 2 ||
        ids.length > 4 ||
        isUser ||
        isRecalled ||
        replyDeferred ||
        isSystemEvent) {
      return const [];
    }
    final start = indices[ids.first];
    if (start == null || start + ids.length >= index) return const [];
    for (var i = 0; i < ids.length; i++) {
      final source = visible[start + i];
      if (source.id != ids[i] || !source._canSnapshot) return const [];
    }
    return visible.sublist(start, start + ids.length);
  }

  bool get isUser => !isSystemEvent && sender == LunaMessageSender.user;
  // The call itself owns the call ID. Speech and photos have their own msg_* IDs.
  bool get isCallRecord => id == callId;
  bool get isCallTranscript => callId != null && !isCallRecord && !hasPhotos;
  bool get hasText => text.trim().isNotEmpty;
  bool get hasPhotos => photos.isNotEmpty;
  bool get hasSticker => sticker != null;
  int get visualAttachmentCount => photos.length + (hasSticker ? 1 : 0);
  bool get isRecalled => recall != null || groupRecalled;
  bool get hasReaction =>
      reactionEmoji != null && reactionEmoji!.trim().isNotEmpty;
  bool get hasGroupReactions => groupReactions.isNotEmpty;
  String? get failedReplyGroupId =>
      isUser && replyState == LunaReplyState.failed
      ? replyGroupId ?? replyTurnId
      : null;

  LunaChatMessage markReplyFailed() => copyWith(
    replyState: LunaReplyState.failed,
    replyGroupId: replyTurnId,
    completeReply: true,
  );

  LunaChatMessage copyWith({
    String? text,
    List<LunaPickedPhoto>? photos,
    String? senderCardId,
    String? senderName,
    List<String>? mentionedCardIds,
    bool? isMentionAll,
    Map<String, String>? groupReactions,
    bool? groupRecalled,
    String? reactionEmoji,
    ({String text, int atMs})? recall,
    bool clearReaction = false,
    int? sentAtMs,
    int? sentAtOffsetMinutes,
    String? localDate,
    String? replyGroupId,
    String? replyTurnId,
    LunaReplyState? replyState,
    bool? replyDeferred,
    ReplyDeliveryTiming? deliveryTiming,
    bool completeReply = false,
  }) {
    final nextReplyState =
        replyState ?? (completeReply ? null : this.replyState);
    return LunaChatMessage(
      id: id,
      sender: sender,
      text: text ?? this.text,
      voicePath: voicePath,
      callId: callId,
      snapshotIds: snapshotIds,
      photos: photos ?? this.photos,
      sticker: sticker,
      senderCardId: senderCardId ?? this.senderCardId,
      senderName: senderName ?? this.senderName,
      mentionedCardIds: mentionedCardIds ?? this.mentionedCardIds,
      isMentionAll: isMentionAll ?? this.isMentionAll,
      mentionsUser: mentionsUser,
      groupMentionRanges: groupMentionRanges,
      isSystemEvent: isSystemEvent,
      groupPosition: groupPosition,
      groupReactions: groupReactions ?? this.groupReactions,
      groupRecalled: groupRecalled ?? this.groupRecalled,
      sentAtMs: sentAtMs ?? this.sentAtMs,
      sentAtOffsetMinutes: sentAtOffsetMinutes ?? this.sentAtOffsetMinutes,
      localDate: localDate ?? this.localDate,
      replyToMessageId: replyToMessageId,
      replyGroupId: replyGroupId ?? this.replyGroupId,
      interjectedDuringReplyId: nextReplyState == null
          ? null
          : interjectedDuringReplyId,
      replyTurnId: completeReply ? null : replyTurnId ?? this.replyTurnId,
      replyState: nextReplyState,
      replyDeferred: completeReply
          ? false
          : replyDeferred ?? this.replyDeferred,
      deliveryTiming: completeReply
          ? null
          : deliveryTiming ?? this.deliveryTiming,
      recall: recall ?? this.recall,
      reactionEmoji: clearReaction
          ? null
          : (reactionEmoji ?? this.reactionEmoji),
    );
  }
}

/// Lightweight summary model for a conversation item in the sidebar history.
@immutable
class LunaConversationSummary {
  const LunaConversationSummary({
    required this.id,
    required this.title,
    this.characterCardId,
    this.groupId,
    this.isPinned = false,
    this.isArchived = false,
    this.hasUnread = false,
  });

  final String id;
  final String title;
  final String? characterCardId;
  final String? groupId;
  final bool isPinned;
  final bool isArchived;
  final bool hasUnread;

  bool get isGroup => groupId != null;

  String characterCardIdOr(String defaultId) {
    final id = characterCardId;
    return id == null || id.trim().isEmpty ? defaultId : id;
  }

  LunaConversationSummary copyWith({
    String? title,
    String? characterCardId,
    bool? isPinned,
    bool? isArchived,
    bool? hasUnread,
  }) {
    return LunaConversationSummary(
      id: id,
      title: title ?? this.title,
      characterCardId: characterCardId ?? this.characterCardId,
      groupId: groupId,
      isPinned: isPinned ?? this.isPinned,
      isArchived: isArchived ?? this.isArchived,
      hasUnread: hasUnread ?? this.hasUnread,
    );
  }
}
