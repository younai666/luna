import 'package:flutter/foundation.dart';

import 'package:luna/services/luna_photo_picker.dart';

/// Identifies who authored a message in Luna's conversation feed.
enum LunaMessageSender {
  user,
  ai,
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
  });

  final String id;
  final LunaMessageSender sender;
  final String text;
  final List<LunaPickedPhoto> photos;

  /// Optional native Android emoji reaction added by the AI onto a specific
  /// meaningful user message (e.g. `👍`, `❤️`, `🥰`).
  final String? reactionEmoji;

  bool get isUser => sender == LunaMessageSender.user;
  bool get hasText => text.trim().isNotEmpty;
  bool get hasPhotos => photos.isNotEmpty;
  bool get hasReaction =>
      reactionEmoji != null && reactionEmoji!.trim().isNotEmpty;

  LunaChatMessage copyWith({
    String? text,
    List<LunaPickedPhoto>? photos,
    String? reactionEmoji,
    bool clearReaction = false,
  }) {
    return LunaChatMessage(
      id: id,
      sender: sender,
      text: text ?? this.text,
      photos: photos ?? this.photos,
      reactionEmoji: clearReaction
          ? null
          : (reactionEmoji ?? this.reactionEmoji),
    );
  }
}
