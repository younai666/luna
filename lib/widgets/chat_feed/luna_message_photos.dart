part of '../luna_chat_feed.dart';

class _StickerBubble extends StatelessWidget {
  const _StickerBubble({required this.sticker, required this.maxWidth});

  final LunaStickerAttachment sticker;
  final double maxWidth;

  @override
  Widget build(BuildContext context) {
    final hasSize = sticker.width > 0 && sticker.height > 0;
    final ratio = hasSize ? sticker.width / sticker.height : 1.0;
    final cap = math.min(maxWidth, hasSize ? 146.0 : 120.0);
    final width = math.min(cap, cap * ratio);
    final height = width / ratio;
    final thumbnail = Image.file(
      File(sticker.thumbPath),
      cacheWidth: ratio >= 1 ? 448 : null,
      cacheHeight: ratio < 1 ? 448 : null,
      fit: BoxFit.contain,
      excludeFromSemantics: true,
      errorBuilder: (_, _, _) => Center(
        child: LunaGlyph.sticker(
          color: LunaBackdropStyle.glassForegroundOf(context),
        ),
      ),
    );
    return Semantics(
      image: true,
      label: sticker.isAnimated ? '动态表情包' : '表情包',
      child: SizedBox(
        width: math.max(1.0, width),
        height: math.max(1.0, height),
        child: ClipRRect(
          borderRadius: BorderRadius.circular(12),
          child: !sticker.isAnimated
              ? thumbnail
              : Image.file(
                  File(sticker.filePath),
                  cacheWidth: ratio >= 1 ? 448 : null,
                  cacheHeight: ratio < 1 ? 448 : null,
                  fit: BoxFit.contain,
                  excludeFromSemantics: true,
                  frameBuilder: (_, frame, index, loaded) =>
                      index == null && !loaded ? thumbnail : frame,
                  errorBuilder: (_, _, _) => thumbnail,
                ),
        ),
      ),
    );
  }
}

extension _FeedPhotos on _LunaChatFeedState {
  // Enumerate only on tap. Never trigger a history read or decode the whole album.
  List<LunaGalleryPhoto> _gallery() => [
    for (final message in widget.messages)
      if (!message.isRecalled)
        for (final (index, photo) in message.photos.indexed)
          if (photo.path.isNotEmpty)
            (path: photo.path, tag: (message.id, index)),
  ];
}

class _PhotoBubbleGroup extends StatelessWidget {
  const _PhotoBubbleGroup({
    required this.photos,
    required this.messageId,
    required this.maxWidth,
    required this.gallery,
    required this.alignRight,
    this.onReply,
  });

  final List<LunaPickedPhoto> photos;
  final String messageId;
  final List<LunaGalleryPhoto> Function() gallery;
  final double maxWidth;
  final bool alignRight;
  final VoidCallback? onReply;

  @override
  Widget build(BuildContext context) {
    if (photos.length == 1) {
      return _PhotoPreviewBubble(
        photo: photos.first,
        gallery: gallery,
        outgoing: alignRight,
        heroTag: (messageId, 0),
        width: math.min(220.0, maxWidth),
        height: 176.0,
        onReply: onReply,
      );
    }

    final double tileSize = math.min(126.0, (maxWidth - 8.0) * 0.5);
    return ConstrainedBox(
      constraints: BoxConstraints(maxWidth: maxWidth),
      child: Wrap(
        spacing: 8.0,
        runSpacing: 8.0,
        alignment: alignRight ? WrapAlignment.end : WrapAlignment.start,
        children: <Widget>[
          for (final (index, photo) in photos.indexed)
            _PhotoPreviewBubble(
              photo: photo,
              gallery: gallery,
              outgoing: alignRight,
              heroTag: (messageId, index),
              width: tileSize,
              height: tileSize,
              onReply: onReply,
            ),
        ],
      ),
    );
  }
}

class _PhotoPreviewBubble extends StatelessWidget {
  const _PhotoPreviewBubble({
    required this.photo,
    required this.heroTag,
    required this.outgoing,
    required this.gallery,
    required this.width,
    required this.height,
    this.onReply,
  });

  final LunaPickedPhoto photo;
  final Object heroTag;
  final bool outgoing;
  final List<LunaGalleryPhoto> Function() gallery;
  final double width;
  final double height;
  final VoidCallback? onReply;

  static Widget _fallback(Color fill, Color iconColor) => ColoredBox(
    color: fill,
    child: Center(child: LunaGlyph.photo(size: 28.0, color: iconColor)),
  );

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme? scheme = isStandard
        ? prism.Theme.of(context).colorScheme
        : null;
    final Color fill =
        scheme?.surfaceContainerHighest ?? const Color(0xFF141416);
    final Color iconColor = scheme?.onSurfaceVariant ?? LunaColors.pureWhite;
    final Color borderColor =
        scheme?.outlineVariant.withValues(alpha: 0.36) ??
        LunaColors.userBubbleBorder;
    final preview = Container(
      width: width,
      height: height,
      decoration: BoxDecoration(
        color: fill,
        borderRadius: BorderRadius.circular(18.0),
        border: Border.all(color: borderColor, width: 0.6),
      ),
      child: ClipRRect(
        borderRadius: BorderRadius.circular(17.4),
        child: photo.path.isEmpty
            ? _fallback(fill, iconColor)
            : LunaCoverFileImage(
                path: photo.path,
                resizeGif:
                    photo.path.toLowerCase().endsWith('.gif') ||
                    photo.name.toLowerCase().endsWith('.gif'),
                errorBuilder: (_, _, _) => _fallback(fill, iconColor),
              ),
      ),
    );
    final tag = heroTag;
    if (photo.path.isEmpty) return preview;
    void open() {
      LunaDiagnostics.record(LunaEvent.mediaOpened);
      showLunaPhotoViewer(context, gallery(), tag);
    }

    return Semantics(
      button: true,
      label: outgoing ? '放大图片' : '放大 AI 图片',
      child: LunaPhotoActions(
        path: photo.path,
        onTap: open,
        onReply: onReply,
        child: HeroMode(
          enabled: !MediaQuery.disableAnimationsOf(context),
          child: Hero(tag: tag, child: preview),
        ),
      ),
    );
  }
}
