import 'package:flutter/foundation.dart';

import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/src/rust/api/reply_delivery.dart';

/// Identifies who authored a message in Luna's conversation feed.
enum LunaMessageSender { user, ai }

enum LunaReplyState { pending, failed }

/// Live reply activity for the open conversation.
enum LunaTopPillStatus { idle, typing }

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

  bool get isUser => sender == LunaMessageSender.user;
  bool get hasText => text.trim().isNotEmpty;
  bool get hasPhotos => photos.isNotEmpty;
  bool get isRecalled => recall != null;
  bool get hasReaction =>
      reactionEmoji != null && reactionEmoji!.trim().isNotEmpty;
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
      photos: photos ?? this.photos,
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
    this.isPinned = false,
    this.isArchived = false,
    this.hasUnread = false,
  });

  final String id;
  final String title;
  final String? characterCardId;
  final bool isPinned;
  final bool isArchived;
  final bool hasUnread;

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
      isPinned: isPinned ?? this.isPinned,
      isArchived: isArchived ?? this.isArchived,
      hasUnread: hasUnread ?? this.hasUnread,
    );
  }
}
