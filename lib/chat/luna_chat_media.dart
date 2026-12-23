part of '../luna_chat_engine.dart';

extension _LunaChatMedia on LunaChatEngine {
  static final RegExp _gifNegationRegex = RegExp(
    r"(别|不要|不用|发不了|没法|不能|为什么|为啥|怎么不|不支持|don't|cannot|can't|why\b)",
    caseSensitive: false,
  );
  static final RegExp _gifRequestVerbRegex = RegExp(
    r'(发|来|做|画|生|给|变|转|弄|整|要|\bsend\b|\bmake\b|\bgenerate\b|\bcreate\b|\bgive\b)',
    caseSensitive: false,
  );

  static final RegExp _gifClauseSplitRegex = RegExp(r'[，,。！？!?\n；;]+');

  bool _looksLikeGifRequest(String text) {
    final trimmed = text.trim();
    if (!LunaChatEngine._gifIntentRegex.hasMatch(trimmed)) return false;
    final clauses = trimmed
        .split(_gifClauseSplitRegex)
        .map((c) => c.trim())
        .where((c) => c.isNotEmpty)
        .toList();
    for (final clause in clauses) {
      if (!LunaChatEngine._gifIntentRegex.hasMatch(clause)) continue;
      if (_gifNegationRegex.hasMatch(clause)) continue;
      if (_gifRequestVerbRegex.hasMatch(clause)) return true;
    }
    return false;
  }

  Future<LunaPickedPhoto?> _prepareReplyImage({
    required _LunaReplyTurn turn,
    required ImageGenDirectiveDto directive,
    required String cardId,
    required List<LunaChatMessage> history,
  }) async {
    final conversationId = turn.conversationId;

    ChatImageInput? referenceImage;
    if (directive.useImg2Img) {
      final int recentFloor = math.max(0, history.length - 8);
      LunaPickedPhoto? targetPhoto;
      for (int i = history.length - 1; i >= recentFloor; i--) {
        final LunaChatMessage m = history[i];
        if (m.isUser && m.photos.isNotEmpty) {
          targetPhoto = m.photos.last;
          break;
        }
      }
      if (targetPhoto == null) {
        for (int i = history.length - 1; i >= recentFloor; i--) {
          final LunaChatMessage m = history[i];
          if (m.photos.isNotEmpty) {
            targetPhoto = m.photos.last;
            break;
          }
        }
      }
      if (targetPhoto == null) {
        for (int i = recentFloor - 1; i >= 0; i--) {
          final LunaChatMessage m = history[i];
          if (m.isUser && m.photos.isNotEmpty) {
            targetPhoto = m.photos.last;
            break;
          }
        }
      }
      if (targetPhoto != null) {
        final LunaEncodedPhoto? encoded = await _loadEncodedPhoto(targetPhoto);
        if (encoded != null) {
          referenceImage = ChatImageInput(
            mimeType: encoded.mimeType,
            base64Data: encoded.base64Data,
          );
        }
      }
    }

    if (!_isCurrentReply(turn)) return null;
    final result = await LunaRustBridge.generateImage(
      cardId: cardId,
      prompt: directive.prompt,
      isGif: directive.isGif,
      referenceImage: referenceImage,
    );
    if (!_isCurrentReply(turn)) return null;
    if (result == null || !result.ok) {
      throw const _LunaReplyFailure(LunaEvent.imageFailed);
    }
    final savedPhoto = await LunaPhotoPicker.saveGeneratedMedia(
      base64Data: result.base64Data,
      mimeType: result.mimeType,
      isSpriteSheetForGif: result.isSpriteSheetForGif,
    );
    if (!_isCurrentReply(turn)) return null;
    if (savedPhoto == null) {
      throw const _LunaReplyFailure(LunaEvent.mediaSaveFailed);
    }
    try {
      final photos = await LunaChatStorage.persistConversationPhotos(
        conversationId: conversationId,
        photos: [savedPhoto],
      );
      return photos.single;
    } on FileSystemException {
      throw const _LunaReplyFailure(LunaEvent.mediaSaveFailed);
    }
  }

  void _removeCachedPhoto((String, int) key) {
    final removed = _encodedPhotoCache.remove(key);
    if (removed != null) {
      _encodedPhotoCacheBytes -= removed.fold<int>(
        0,
        (bytes, photo) => bytes + photo.base64Data.length,
      );
    }
  }

  Future<LunaEncodedPhoto?> _loadEncodedPhoto(LunaPickedPhoto photo) async =>
      (await _loadPhotoEncoding(photo, 0)).firstOrNull;

  Future<List<LunaEncodedPhoto>> _loadPhotoEncoding(
    LunaPickedPhoto photo,
    int sliceCount,
  ) async {
    final key = (photo.path, sliceCount);
    final cached = _encodedPhotoCache.remove(key);
    if (cached != null) {
      _encodedPhotoCache[key] = cached;
      return cached;
    }
    final encoded = sliceCount != 0
        ? await LunaPhotoPicker.encodePhotoSlicesForVision(photo, sliceCount)
        : [?await LunaPhotoPicker.encodePhotoForVision(photo)];
    if (encoded.isEmpty || _disposed) return encoded;

    final bytes = encoded.fold<int>(
      0,
      (total, image) => total + image.base64Data.length,
    );
    if (bytes <= LunaChatEngine._encodedPhotoCacheBudget) {
      _removeCachedPhoto(key);
      while (_encodedPhotoCacheBytes + bytes >
          LunaChatEngine._encodedPhotoCacheBudget) {
        _removeCachedPhoto(_encodedPhotoCache.keys.first);
      }
      _encodedPhotoCache[key] = encoded;
      _encodedPhotoCacheBytes += bytes;
    }
    return encoded;
  }
}
