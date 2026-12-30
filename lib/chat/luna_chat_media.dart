part of '../luna_chat_engine.dart';

extension _LunaChatMedia on LunaChatEngine {
  Future<({LunaPickedPhoto? photo, LunaEvent? failure})> _prepareReplyImage({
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
            filePath: encoded.filePath,
          );
        }
      }
    }

    if (!_isCurrentReply(turn)) return (photo: null, failure: null);
    final result = await LunaRustBridge.generateImage(
      cardId: cardId,
      prompt: directive.prompt,
      isGif: directive.isGif,
      referenceImage: referenceImage,
    );
    if (!_isCurrentReply(turn)) {
      if (result?.savedPath case final path? when path.isNotEmpty) {
        unawaited(File(path).delete().then((_) {}, onError: (_) {}));
      }
      return (photo: null, failure: null);
    }
    if (result == null || !result.ok) {
      return (photo: null, failure: LunaEvent.imageFailed);
    }
    final savedPhoto = await LunaPhotoPicker.saveGeneratedMedia(
      base64Data: result.base64Data,
      filePath: result.savedPath,
      mimeType: result.mimeType,
      isSpriteSheetForGif: result.isSpriteSheetForGif,
    );
    if (!_isCurrentReply(turn)) return (photo: null, failure: null);
    if (savedPhoto == null) {
      return (photo: null, failure: LunaEvent.mediaSaveFailed);
    }
    try {
      final photos = await LunaChatStorage.persistConversationPhotos(
        conversationId: conversationId,
        photos: [savedPhoto],
      );
      return (photo: photos.single, failure: null);
    } on FileSystemException {
      return (photo: null, failure: LunaEvent.mediaSaveFailed);
    }
  }

  void _removeCachedPhoto((String, int) key) {
    final removed = _encodedPhotoCache.remove(key);
    if (removed != null) {
      _encodedPhotoCacheBytes -= removed.fold<int>(
        0,
        (bytes, photo) => bytes + photo.encodedLength,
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
        ? await LunaPhotoPicker.encodePhotoSlicesForVision(
            photo,
            sliceCount,
            preferFile: true,
          )
        : [?await LunaPhotoPicker.encodePhotoForVision(photo, preferFile: true)];
    if (encoded.isEmpty || _disposed) return encoded;

    final bytes = encoded.fold<int>(
      0,
      (total, image) => total + image.encodedLength,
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
