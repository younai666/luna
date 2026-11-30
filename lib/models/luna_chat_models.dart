import 'package:flutter/foundation.dart';

import 'package:luna/services/luna_photo_picker.dart';

/// Identifies who authored a message in Luna's conversation feed.
enum LunaMessageSender { user, ai }

enum LunaReplyState { pending, failed }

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
    this.localDate,
    this.recall,
    this.replyToMessageId,
    this.replyGroupId,
    this.replyTurnId,
    this.replyState,
    this.replyDeferred = false,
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
  final String? localDate;
  final ({String text, int atMs})? recall;
  final String? replyToMessageId;

  /// The user turn that produced this assistant segment, even after delivery.
  final String? replyGroupId;

  /// The first user message ID of an unfinished reply. Shared by the merged
  /// user messages and any validated assistant segments awaiting delivery.
  final String? replyTurnId;
  final LunaReplyState? replyState;
  final bool replyDeferred;

  bool get isUser => sender == LunaMessageSender.user;
  bool get hasText => text.trim().isNotEmpty;
  bool get hasPhotos => photos.isNotEmpty;
  bool get isRecalled => recall != null;
  bool get hasReaction =>
      reactionEmoji != null && reactionEmoji!.trim().isNotEmpty;

  LunaChatMessage copyWith({
    String? text,
    List<LunaPickedPhoto>? photos,
    String? reactionEmoji,
    ({String text, int atMs})? recall,
    bool clearReaction = false,
    int? sentAtMs,
    LunaReplyState? replyState,
    bool? replyDeferred,
    bool completeReply = false,
  }) {
    return LunaChatMessage(
      id: id,
      sender: sender,
      text: text ?? this.text,
      photos: photos ?? this.photos,
      sentAtMs: sentAtMs ?? this.sentAtMs,
      localDate: localDate,
      replyToMessageId: replyToMessageId,
      replyGroupId: replyGroupId,
      replyTurnId: completeReply ? null : replyTurnId,
      replyState: completeReply ? null : replyState ?? this.replyState,
      replyDeferred: completeReply
          ? false
          : replyDeferred ?? this.replyDeferred,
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
  });

  final String id;
  final String title;
  final String? characterCardId;
  final bool isPinned;
  final bool isArchived;

  LunaConversationSummary copyWith({
    String? title,
    String? characterCardId,
    bool? isPinned,
    bool? isArchived,
  }) {
    return LunaConversationSummary(
      id: id,
      title: title ?? this.title,
      characterCardId: characterCardId ?? this.characterCardId,
      isPinned: isPinned ?? this.isPinned,
      isArchived: isArchived ?? this.isArchived,
    );
  }
}
