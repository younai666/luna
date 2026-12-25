import 'package:flutter/material.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_icons.dart';

class LunaReplyExcerpt extends StatelessWidget {
  const LunaReplyExcerpt({
    super.key,
    required this.source,
    this.inComposer = false,
    this.color,
    this.fontSize,
  });

  final LunaChatMessage? source;
  final bool inComposer;
  final Color? color;
  final double? fontSize;

  static final _whitespace = RegExp(r'\s+');

  @override
  Widget build(BuildContext context) {
    final message = source;
    final bool recalled = message?.isRecalled ?? false;
    final sticker = recalled ? null : message?.sticker;
    final mediaPath = recalled
        ? null
        : sticker?.thumbPath ?? message?.photos.firstOrNull?.path;
    final hasSender = message?.senderName?.trim().isNotEmpty == true;
    final body = switch (message) {
      null => '原消息不可用',
      _ when recalled => '原消息已撤回',
      _ when message.hasText =>
        message.text.replaceAll(_whitespace, ' ').trim(),
      _ when sticker != null => hasSender ? '[表情包]' : '表情包',
      _ => hasSender ? '[图片]' : '图片',
    };
    final summary = hasSender ? '${message!.senderName}: $body' : body;
    final Color defaultColor =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
            LunaThemeScope.maybeOf(context) != null
        ? prism.Theme.of(context).colorScheme.onSurfaceVariant
        : LunaBackdropStyle.glassForegroundOf(
            context,
          ).withValues(alpha: inComposer ? 0.80 : 0.73);
    final foreground = color ?? defaultColor;
    final double photoSize = inComposer ? 26 : 22;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (mediaPath != null) ...[
          Semantics(
            image: true,
            label: sticker == null ? '引用图片' : '引用表情包',
            child: SizedBox.square(
              dimension: photoSize,
              child: ClipRRect(
                borderRadius: BorderRadius.circular(7),
                child: LunaCoverFileImage(
                  path: mediaPath,
                  errorBuilder: (_, _, _) => ColoredBox(
                    color: foreground.withAlpha(0x1C),
                    child: Center(
                      child: sticker == null
                          ? LunaGlyph.photo(size: 14, color: foreground)
                          : LunaGlyph.sticker(size: 14, color: foreground),
                    ),
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(width: 6),
        ],
        Flexible(
          child: Text(
            summary,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              color: foreground,
              fontSize: fontSize ?? (inComposer ? 14 : 13),
              height: 1.28,
            ),
          ),
        ),
      ],
    );
  }
}
