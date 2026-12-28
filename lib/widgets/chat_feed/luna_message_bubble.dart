part of '../luna_chat_feed.dart';

class _LunaMessageBubble extends StatefulWidget {
  const _LunaMessageBubble({
    required this.message,
    required this.snapshot,
    required this.animateEntrance,
    required this.replyLead,
    required this.emojiCount,
    required this.gallery,
    required this.characterDisplayName,
    required this.borderRadius,
    required this.groupMotion,
    this.groupReactionNameFor,
    this.isGroupChat = false,
    this.animateReaction = false,
    this.isSelecting = false,
    this.selectionSessionId = 0,
    this.initialSelection = const TextSelection.collapsed(offset: 0),
    this.lockedTextWidth,
    this.onLongPressSelect,
    this.onDismissSelection,
    this.replySource,
    this.onReply,
    this.onRetry,
    this.onJumpToReplySource,
    this.highlightGeneration,
  });

  final LunaChatMessage message;
  final List<LunaChatMessage> snapshot;
  final bool animateEntrance;
  final Duration replyLead;
  final int emojiCount;
  final List<LunaGalleryPhoto> Function() gallery;
  final String characterDisplayName;
  final BorderRadius borderRadius;
  final Duration groupMotion;
  final String Function(String)? groupReactionNameFor;
  final bool isGroupChat;
  final bool animateReaction;
  final bool isSelecting;
  final int selectionSessionId;
  final TextSelection initialSelection;
  final double? lockedTextWidth;
  final void Function(TextSelection selection, double measuredWidth)?
  onLongPressSelect;
  final VoidCallback? onDismissSelection;
  final LunaChatMessage? replySource;
  final VoidCallback? onReply;
  final VoidCallback? onRetry;
  final VoidCallback? onJumpToReplySource;
  final int? highlightGeneration;

  @override
  State<_LunaMessageBubble> createState() => _LunaMessageBubbleState();
}

class _LunaMessageBubbleState extends State<_LunaMessageBubble>
    with SingleTickerProviderStateMixin {
  late final GlobalKey _textKey = GlobalKey();
  AnimationController? _recallMotion;
  ({
    String text,
    BorderRadius radius,
    double width,
    double height,
    bool user,
    bool isMedia,
    int emojiCount,
  })?
  _outgoingRecall;

  @override
  void didUpdateWidget(covariant _LunaMessageBubble oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.message.isRecalled || !widget.message.isRecalled) return;
    final previousBox = context.findRenderObject();
    if (widget.groupMotion != Duration.zero &&
        previousBox is RenderBox &&
        previousBox.hasSize) {
      final isMedia =
          oldWidget.message.text.isEmpty &&
          (oldWidget.message.hasPhotos || oldWidget.message.hasSticker);
      _outgoingRecall = (
        text: oldWidget.message.text,
        user: oldWidget.message.isUser,
        isMedia: isMedia,
        emojiCount: oldWidget.emojiCount,
        radius: oldWidget.borderRadius,
        width: previousBox.size.width,
        height: previousBox.size.height,
      );
      _recallMotion ??=
          AnimationController(vsync: this, duration: LunaChatFeed.recallMotion)
            ..addStatusListener((status) {
              if (status == AnimationStatus.completed) {
                setState(() => _outgoingRecall = null);
              }
            });
      _recallMotion!.forward(from: 0.0);
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted ||
          !widget.message.isRecalled ||
          ModalRoute.of(context)?.isCurrent == false) {
        return;
      }
      final lifecycle = WidgetsBinding.instance.lifecycleState;
      if (lifecycle != null && lifecycle != AppLifecycleState.resumed) return;
      final box = context.findRenderObject();
      if (box is! RenderBox || !box.hasSize) return;
      final viewport = RenderAbstractViewport.maybeOf(box);
      if (viewport case final RenderBox viewportBox when viewportBox.hasSize) {
        final bounds = MatrixUtils.transformRect(
          box.getTransformTo(viewportBox),
          Offset.zero & box.size,
        );
        if (bounds.overlaps(Offset.zero & viewportBox.size)) {
          HapticFeedback.selectionClick();
        }
      }
    });
  }

  @override
  void dispose() {
    _recallMotion?.dispose();
    super.dispose();
  }

  Widget _buildRecalledBubble(
    double maxWidth,
    Color bubbleColor,
    Border? border,
    Color bubbleForeground,
    LunaResolvedTheme theme,
  ) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final bool hasWallpaper = LunaBackdropStyle.hasWallpaperOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final foreground = LunaBackdropStyle.pageForegroundOf(context);
    final name = widget.characterDisplayName.trim();
    const action = '撤回了一条消息';
    final Color pillFill = isStandard
        ? (hasWallpaper
              ? (LunaColors.isLight(foreground)
                    ? const Color(0x66000000)
                    : const Color(0x66FFFFFF))
              : scheme.surfaceContainerHigh)
        : foreground.withAlpha(0x14);
    final Color pillText = isStandard
        ? (hasWallpaper
              ? foreground.withValues(alpha: 0.88)
              : scheme.onSurfaceVariant)
        : foreground.withValues(alpha: 0.63);
    final style = _bubbleTextStyle.copyWith(
      fontSize: 13.5,
      height: 1.25,
      letterSpacing: 0.0,
      color: pillText,
    );
    final notice = widget.isGroupChat
        ? _groupNotice(
            '$name$action',
            key: LunaChatFeed.recalledBubbleKey(widget.message.id),
          )
        : Align(
            alignment: Alignment.topCenter,
            child: _withReplyHighlight(
              BorderRadius.circular(99),
              DecoratedBox(
                key: LunaChatFeed.recalledBubbleKey(widget.message.id),
                decoration: isStandard
                    ? ShapeDecoration(
                        color: pillFill,
                        shape: prism.AppShape.full.copyWith(
                          side: hasWallpaper
                              ? BorderSide(
                                  color: Colors.white.withValues(alpha: 0.14),
                                  width: 0.6,
                                )
                              : BorderSide.none,
                        ),
                      )
                    : BoxDecoration(
                        color: pillFill,
                        border: Border.all(
                          color: foreground.withAlpha(0x24),
                          width: 0.6,
                        ),
                        borderRadius: BorderRadius.circular(99.0),
                      ),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 11.0,
                    vertical: 4.5,
                  ),
                  child: Semantics(
                    label: '$name$action',
                    excludeSemantics: true,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        if (name.isNotEmpty)
                          Flexible(
                            child: Text(
                              name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: style,
                            ),
                          ),
                        Text(action, style: style),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          );
    final outgoing = _outgoingRecall;
    final motion = _recallMotion;
    if (outgoing == null ||
        motion == null ||
        widget.groupMotion == Duration.zero) {
      return notice;
    }
    final oldBubble = ExcludeSemantics(
      child: IgnorePointer(
        child: outgoing.isMedia
            ? Container(
                width: outgoing.width,
                height: outgoing.height,
                decoration: BoxDecoration(
                  color: bubbleColor,
                  border: border,
                  borderRadius: BorderRadius.circular(12),
                ),
              )
            : outgoing.emojiCount > 0
            ? _emojiFrame(
                maxWidth,
                Text(outgoing.text, style: _emojiStyle(outgoing.emojiCount)),
              )
            : _textBubbleFrame(
                maxWidth: maxWidth,
                color: bubbleColor,
                border: border,
                radius: outgoing.radius * theme.bubbleScale,
                padding: theme.messagePadding,
                child: Text(
                  outgoing.text,
                  textWidthBasis: TextWidthBasis.longestLine,
                  style: _bubbleTextStyle.copyWith(
                    color: bubbleForeground,
                    fontSize: theme.messageFontSize,
                  ),
                ),
              ),
      ),
    );
    return AnimatedBuilder(
      animation: motion,
      child: notice,
      builder: (context, child) {
        final value = motion.value;
        final fadeOut = const Interval(
          0.0,
          0.58,
          curve: Curves.easeOutCubic,
        ).transform(value);
        final fadeIn = const Interval(
          0.32,
          1.0,
          curve: Curves.easeOutCubic,
        ).transform(value);
        final height =
            outgoing.height * (1 - Curves.easeInOutCubic.transform(value));
        return ClipRect(
          child: Stack(
            clipBehavior: Clip.none,
            children: [
              SizedBox(height: height),
              FadeTransition(
                opacity: AlwaysStoppedAnimation<double>(fadeIn),
                child: Transform.scale(
                  scale: 0.97 + 0.03 * fadeIn,
                  child: child,
                ),
              ),
              if (fadeOut < 1.0)
                Positioned(
                  top: 0,
                  left: 0,
                  right: 0,
                  child: Align(
                    alignment: outgoing.user
                        ? Alignment.topRight
                        : Alignment.topLeft,
                    child: FadeTransition(
                      opacity: AlwaysStoppedAnimation<double>(1.0 - fadeOut),
                      child: Transform.scale(
                        alignment: outgoing.user
                            ? Alignment.topRight
                            : Alignment.topLeft,
                        scale: 1.0 - 0.10 * fadeOut,
                        child: oldBubble,
                      ),
                    ),
                  ),
                ),
            ],
          ),
        );
      },
    );
  }

  Widget _groupNotice(String text, {Key? key}) {
    final bool hasWallpaper = LunaBackdropStyle.hasWallpaperOf(context);
    final Color ink = LunaBackdropStyle.pageForegroundOf(context);
    return Padding(
      key: key,
      padding: const EdgeInsets.symmetric(vertical: 4, horizontal: 8),
      child: Text(
        text,
        textAlign: TextAlign.center,
        style: _bubbleTextStyle.copyWith(
          color: ink.withValues(alpha: hasWallpaper ? 0.86 : 0.63),
          fontSize: 13,
          height: 1.3,
          letterSpacing: 0,
          shadows: LunaBackdropStyle.wallpaperShadowsOf(context),
        ),
      ),
    );
  }

  TextStyle _emojiStyle(int count) => TextStyle(
    fontSize: const [0.0, 64.0, 48.0, 38.0][count],
    height: 1.2,
    color: LunaBackdropStyle.pageForegroundOf(context),
  );

  Widget _emojiFrame(double maxWidth, Widget? child, {Key? key}) => Container(
    key: key,
    constraints: BoxConstraints(maxWidth: maxWidth),
    padding: const EdgeInsets.symmetric(vertical: 3),
    child: child,
  );

  Widget _textBubbleFrame({
    Key? key,
    required double maxWidth,
    required Color color,
    required Border? border,
    required BorderRadius? radius,
    required EdgeInsets padding,
    required Widget? child,
  }) => Container(
    key: key,
    constraints: BoxConstraints(maxWidth: maxWidth),
    padding: padding,
    decoration: BoxDecoration(
      color: color,
      border: border,
      borderRadius: radius,
    ),
    child: child,
  );

  static const TextStyle _bubbleTextStyle = TextStyle(
    height: 1.42,
    fontWeight: FontWeight.w400,
    letterSpacing: 0.15,
  );

  static final RegExp _tokenRegex = RegExp(
    '[^\\s，。！？、；：,.!?\\n()（）「」『』“”‘’"\'—…·~～【】\\[\\]]+',
  );

  /// Prioritizes selecting the specific keyword/phrase under the user's finger
  /// when the message contains multiple clauses; otherwise defaults to selecting
  /// the entire message cleanly.
  static TextSelection resolveSmartSelection(String text, int offset) {
    if (text.isEmpty) return const TextSelection.collapsed(offset: 0);
    final List<RegExpMatch> tokens = _tokenRegex.allMatches(text).toList();
    if (tokens.length >= 2) {
      final int clamped = offset.clamp(0, text.length);
      for (final RegExpMatch m in tokens) {
        if (clamped >= m.start && clamped <= m.end) {
          return TextSelection(baseOffset: m.start, extentOffset: m.end);
        }
      }
      for (final RegExpMatch m in tokens) {
        if ((clamped - m.start).abs() <= 1 || (clamped - m.end).abs() <= 1) {
          return TextSelection(baseOffset: m.start, extentOffset: m.end);
        }
      }
    }
    return TextSelection(baseOffset: 0, extentOffset: text.length);
  }

  Widget _withReplyHighlight(BorderRadius radius, Widget child) {
    final generation = widget.highlightGeneration;
    if (generation == null) return child;
    final reduceMotion = MediaQuery.disableAnimationsOf(context);
    final Color accent = LunaThemeScope.of(context).accentColor;
    return Stack(
      clipBehavior: Clip.none,
      children: [
        child,
        Positioned.fill(
          child: IgnorePointer(
            child: TweenAnimationBuilder<double>(
              key: ValueKey(generation),
              duration: reduceMotion
                  ? Duration.zero
                  : const Duration(milliseconds: 840),
              curve: Curves.easeInCubic,
              tween: Tween(begin: 1, end: reduceMotion ? 1 : 0),
              builder: (context, strength, _) => DecoratedBox(
                key: LunaChatFeed.replyHighlightKey(widget.message.id),
                decoration: BoxDecoration(
                  color: accent.withValues(alpha: 0.16 * strength),
                  borderRadius: radius,
                  border: Border.all(
                    color: accent.withValues(alpha: 0.58 * strength),
                    width: 1.2,
                  ),
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildReplyExcerpt(
    Color foreground,
    Color bubbleColor,
    LunaResolvedTheme theme,
  ) {
    final onTap = widget.onJumpToReplySource;
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final Color barColor = LunaColors.accentOnFill(
      LunaThemeScope.of(context).accentColor,
      bubbleColor,
    );
    final fill = LunaColors.isLight(bubbleColor)
        ? LunaColors.pureWhite
        : LunaColors.pureBlack;
    final excerpt = DecoratedBox(
      decoration: BoxDecoration(
        color: fill.withValues(alpha: isStandard ? 0.22 : 0.14),
        border: Border.all(
          color: foreground.withValues(alpha: isStandard ? 0.12 : 0.16),
          width: 0.55,
        ),
        borderRadius: BorderRadius.circular(10),
      ),
      child: Padding(
        padding:
            const EdgeInsets.symmetric(horizontal: 9, vertical: 5.5) *
            theme.bubbleScale,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (isStandard) ...[
              Container(
                width: 2.5,
                height: 15,
                decoration: BoxDecoration(
                  color: barColor.withValues(alpha: 0.78),
                  borderRadius: BorderRadius.circular(2),
                ),
              ),
              const SizedBox(width: 7),
            ],
            Flexible(
              child: LunaReplyExcerpt(
                source: widget.replySource,
                fontSize: 13 * theme.messageScale,
                color: foreground,
              ),
            ),
          ],
        ),
      ),
    );
    if (onTap == null) return excerpt;
    return TextFieldTapRegion(
      child: Semantics(
        button: true,
        label: '跳转到引用消息',
        child: GestureDetector(
          key: LunaChatFeed.replyLinkKey(widget.message.id),
          behavior: HitTestBehavior.opaque,
          onTap: onTap,
          child: excerpt,
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final LunaChatMessage message = widget.message;
    Widget entrance(Widget child) => _AnimatedMessageBubble(
      isUser: message.isUser,
      isSticker: message.hasSticker,
      isSystemEvent: message.isSystemEvent,
      animateEntrance: widget.animateEntrance,
      replyLead: widget.replyLead,
      child: child,
    );
    if (message.isSystemEvent) return entrance(_groupNotice(message.text));
    final bool isSelecting = widget.isSelecting;
    final bool canSelect =
        message.voicePath == null &&
        !isSelecting &&
        widget.onLongPressSelect != null;
    final double maxWidth = MediaQuery.sizeOf(context).width * 0.78;
    final Key bubbleKey = message.isUser
        ? LunaChatFeed.userBubbleKey(message.id)
        : LunaChatFeed.aiBubbleKey(message.id);

    final LunaResolvedTheme resolved = LunaThemeScope.of(context);
    final bool isStandard = !resolved.isLiquidGlass;
    final bool overWallpaper = LunaBackdropStyle.hasWallpaperOf(context);
    final Color bubbleColor = message.isUser
        ? resolved.userBubbleColor
        : resolved.aiBubbleColor;
    final Color foreground = isStandard
        ? (message.isUser
              ? resolved.userBubbleForeground
              : resolved.aiBubbleForeground)
        : LunaColors.onFill(bubbleColor);
    final emoji = widget.emojiCount > 0;
    final textStyle = emoji
        ? _emojiStyle(widget.emojiCount)
        : _bubbleTextStyle.copyWith(
            color: foreground,
            fontSize: resolved.messageFontSize,
          );
    final Border? border = isStandard
        ? ((overWallpaper || (!message.isUser && resolved.pureBlack))
              ? Border.all(
                  color: resolved.prismScheme.outlineVariant.withValues(
                    alpha: resolved.isDark ? 0.42 : 0.30,
                  ),
                  width: 0.65,
                )
              : null)
        : Border.all(
            color: LunaColors.bubbleBorder(bubbleColor, isUser: message.isUser),
            width: message.isUser ? 0.5 : 0.6,
          );
    if (message.isRecalled) {
      return _buildRecalledBubble(
        maxWidth,
        bubbleColor,
        border,
        foreground,
        resolved,
      );
    }

    final padding = resolved.messagePadding;
    final radius = widget.borderRadius * resolved.bubbleScale;
    Widget buildBubbleCapsule({Key? key}) {
      final Widget? textChild;
      if (message.voicePath case final path?) {
        textChild = VoiceBubble(
          key: ValueKey(path),
          path: path,
          text: message.text,
          style: textStyle,
        );
      } else if (isSelecting) {
        textChild = _AiInlineSelectableText(
          key: ValueKey<String>(
            'sel_${message.id}_${widget.selectionSessionId}',
          ),
          text: message.text,
          style: textStyle,
          initialSelection: widget.initialSelection,
          lockedWidth: widget.lockedTextWidth,
          maxWidth: math.max(40.0, maxWidth - padding.horizontal),
          onDismiss: widget.onDismissSelection,
          onReply: widget.onReply,
        );
      } else if (message.isCallRecord) {
        textChild = Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            LunaGlyph.handset(
              color: foreground,
              size: resolved.messageFontSize,
            ),
            const SizedBox(width: 7),
            Flexible(
              child: Text(
                message.text,
                key: canSelect ? _textKey : null,
                style: textStyle,
              ),
            ),
          ],
        );
      } else if (message.hasText) {
        final ranges = message.groupMentionRanges;
        final bool renderMarkdown = hasLunaMarkdownSyntax(message.text);
        if (!renderMarkdown && ranges.isEmpty) {
          textChild = Text(
            message.text,
            key: canSelect ? _textKey : null,
            textWidthBasis: TextWidthBasis.longestLine,
            style: textStyle,
          );
        } else {
          final Color mentionColor = LunaColors.accentOnFill(
            resolved.accentColor,
            bubbleColor,
          );
          textChild = Text.rich(
            TextSpan(
              children: renderMarkdown
                  ? buildLunaMarkdownSpans(
                      text: message.text,
                      baseStyle: textStyle,
                      foreground: foreground,
                      mentionColor: mentionColor,
                      mentionRanges: [
                        for (final range in ranges)
                          TextRange(start: range.start, end: range.end),
                      ],
                    )
                  : _mentionSpans(message.text, ranges, mentionColor),
            ),
            key: canSelect ? _textKey : null,
            textWidthBasis: TextWidthBasis.longestLine,
            style: textStyle,
          );
        }
      } else {
        textChild = null;
      }
      final quote = message.replyToMessageId == null
          ? null
          : _buildReplyExcerpt(foreground, bubbleColor, resolved);

      final Widget capsule = emoji
          ? _emojiFrame(maxWidth, textChild, key: key)
          : _GroupTransition<BorderRadius>(
              value: radius,
              duration: widget.groupMotion,
              lerp: (a, b, t) => BorderRadius.lerp(a, b, t)!,
              child: quote == null
                  ? textChild
                  : Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        quote,
                        if (textChild != null) ...[
                          const SizedBox(height: 7),
                          textChild,
                        ],
                      ],
                    ),
              builder: (context, radius, child) => _textBubbleFrame(
                key: key,
                maxWidth: maxWidth,
                color: bubbleColor,
                border: border,
                radius: radius,
                padding: padding,
                child: child,
              ),
            );

      if (canSelect) {
        return GestureDetector(
          behavior: HitTestBehavior.opaque,
          onLongPressStart: (LongPressStartDetails details) {
            final RenderObject? renderObject = _textKey.currentContext
                ?.findRenderObject();
            if (renderObject is! RenderParagraph || !renderObject.hasSize) {
              return;
            }
            final Offset localInText = renderObject.globalToLocal(
              details.globalPosition,
            );
            final TextPosition pos = renderObject.getPositionForOffset(
              localInText,
            );
            widget.onLongPressSelect!(
              resolveSmartSelection(message.text, pos.offset),
              renderObject.size.width,
            );
          },
          child: capsule,
        );
      }
      return capsule;
    }

    Widget content;
    if (message.hasPhotos || message.hasSticker) {
      content = Column(
        key: bubbleKey,
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: message.isUser
            ? CrossAxisAlignment.end
            : CrossAxisAlignment.start,
        children: <Widget>[
          if (!message.hasText && message.replyToMessageId != null) ...[
            buildBubbleCapsule(),
            const SizedBox(height: 6),
          ],
          if (message.hasPhotos)
            _PhotoBubbleGroup(
              gallery: widget.gallery,
              photos: message.photos,
              messageId: message.id,
              maxWidth: maxWidth,
              alignRight: message.isUser,
              onReply: widget.onReply,
            ),
          if (message.sticker case final sticker?)
            _StickerBubble(sticker: sticker, maxWidth: maxWidth),
          if (message.hasText) ...<Widget>[
            const SizedBox(height: 8.0),
            buildBubbleCapsule(),
          ],
        ],
      );
    } else {
      content = buildBubbleCapsule(key: bubbleKey);
    }

    if (widget.snapshot.isNotEmpty) {
      content = Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          content,
          const SizedBox(height: 6),
          _PerspectiveSnapshot(
            key: ValueKey('snapshot-${message.id}'),
            rows: widget.snapshot,
            width: math.min(maxWidth, 268),
          ),
        ],
      );
    }
    content = _withReplyHighlight(radius, content);
    if (message.hasReaction ||
        message.hasGroupReactions ||
        widget.isGroupChat) {
      Widget? badge;
      if (message.hasGroupReactions) {
        final counts = <String, int>{};
        for (final emoji in message.groupReactions.values) {
          counts.update(emoji, (count) => count + 1, ifAbsent: () => 1);
        }
        final display = _AnimatedReactionBadge(
          key: LunaChatFeed.reactionBadgeKey(message.id),
          emoji: counts.entries
              .map(
                (entry) => entry.value == 1
                    ? entry.key
                    : '${entry.key} ${entry.value}',
              )
              .join('  '),
          group: true,
          animate: widget.animateReaction,
        );
        final nameFor = widget.groupReactionNameFor;
        badge = nameFor == null
            ? display
            : _GroupReactionRoster(
                message: message,
                nameFor: nameFor,
                child: display,
              );
      } else if (message.hasReaction) {
        badge = _AnimatedReactionBadge(
          key: LunaChatFeed.reactionBadgeKey(message.id),
          emoji: message.reactionEmoji!,
          animate: widget.animateReaction,
        );
      }
      content = widget.isGroupChat
          ? Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: message.isUser
                  ? CrossAxisAlignment.end
                  : CrossAxisAlignment.start,
              children: [
                content,
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 6),
                  child: Transform.translate(
                    offset: const Offset(0, -3),
                    child: LunaGlassReveal(
                      scaleAnchor: message.isUser
                          ? Alignment.bottomRight
                          : Alignment.bottomLeft,
                      child: badge,
                    ),
                  ),
                ),
              ],
            )
          : Stack(
              clipBehavior: Clip.none,
              children: <Widget>[
                content,
                Positioned(
                  right: message.isUser ? 6.0 : null,
                  left: message.isUser ? null : 6.0,
                  bottom: -13.0,
                  child: badge!,
                ),
              ],
            );
    }

    content = entrance(content);
    final onRetry = widget.onRetry;
    final row = Align(
      alignment: message.isUser ? Alignment.centerRight : Alignment.centerLeft,
      child: onRetry == null
          ? content
          : Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                SizedBox.square(
                  dimension: 44,
                  child: Semantics(
                    container: true,
                    label: '重试回复',
                    identifier: 'luna_retry_reply_${message.id}',
                    button: true,
                    onTap: onRetry,
                    excludeSemantics: true,
                    child: IconButton(
                      key: LunaChatFeed.retryButtonKey(message.id),
                      tooltip: '重试回复',
                      onPressed: onRetry,
                      iconSize: 18,
                      color: isStandard
                          ? resolved.prismScheme.error
                          : (LunaBackdropStyle.glassToneOf(context) ==
                                    LunaGlassTone.light
                                ? const Color(0xFFAA3549)
                                : Theme.of(context).colorScheme.error),
                      icon: Builder(
                        builder: (context) => LunaGlyph.warning(
                          size: IconTheme.of(context).size ?? 24,
                          color: IconTheme.of(context).color,
                        ),
                      ),
                    ),
                  ),
                ),
                Flexible(child: content),
              ],
            ),
    );
    final onReply = widget.onReply;
    if (onReply == null || isSelecting) return row;
    return _SwipeToReply(
      leadingBubble: !message.isUser,
      onReply: onReply,
      child: row,
    );
  }
}

/// Cute, ultra-minimalist native Android emoji reaction pill with elastic
/// jelly-pop settle and a delicate 6-point minimalist sparkle burst (0% idle).
class _AnimatedReactionBadge extends StatefulWidget {
  const _AnimatedReactionBadge({
    super.key,
    required this.emoji,
    this.group = false,
    this.animate = true,
  });

  final String emoji;
  final bool group;
  final bool animate;

  @override
  State<_AnimatedReactionBadge> createState() => _AnimatedReactionBadgeState();
}

class _AnimatedReactionBadgeState extends State<_AnimatedReactionBadge>
    with TickerProviderStateMixin {
  static const SpringDescription _popSpring = SpringDescription(
    mass: 1.0,
    stiffness: 330.0,
    damping: 14.5,
  );

  AnimationController? _pop;
  AnimationController? _sparkle;
  Listenable? _motion;
  double _restingPop = 1.0;

  @override
  void initState() {
    super.initState();
    if (widget.animate && !widget.group) _playEntrance(from: 0.0);
  }

  void _playEntrance({required double from}) {
    final pop = _pop ??= AnimationController.unbounded(
      vsync: this,
      value: from,
    );
    final sparkle = _sparkle ??= AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 580),
    );
    _motion ??= Listenable.merge([pop, sparkle]);
    pop
        .animateWith(SpringSimulation(_popSpring, from, 1.0, 2.5))
        .whenComplete(_releaseIfSettled);
    sparkle.forward(from: 0.0).whenComplete(_releaseIfSettled);
  }

  void _releaseIfSettled() {
    final pop = _pop;
    final sparkle = _sparkle;
    if (!mounted || pop == null || pop.isAnimating || sparkle!.isAnimating) {
      return;
    }
    setState(() {
      _restingPop = pop.value;
      _motion = null;
      _pop = null;
      _sparkle = null;
    });
    pop.dispose();
    sparkle.dispose();
  }

  @override
  void didUpdateWidget(covariant _AnimatedReactionBadge oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.animate && oldWidget.emoji != widget.emoji) {
      _playEntrance(from: widget.group ? _pop?.value ?? .91 : .35);
    }
  }

  @override
  void dispose() {
    _pop?.dispose();
    _sparkle?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
        LunaThemeScope.maybeOf(context) != null;
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final light = LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light;
    final Decoration decoration;
    final Color? textColor;
    if (isStandard) {
      final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
      final bool dark = scheme.brightness == Brightness.dark;
      decoration = ShapeDecoration(
        color: LunaSurface.floatingFillOf(context),
        shape: prism.AppShape.full.copyWith(
          side: BorderSide(
            color: scheme.outlineVariant.withValues(alpha: dark ? 0.42 : 0.30),
            width: 0.75,
          ),
        ),
        shadows: <BoxShadow>[
          BoxShadow(
            color: scheme.shadow.withValues(alpha: dark ? 0.34 : 0.10),
            blurRadius: 8.0,
            offset: const Offset(0.0, 2.0),
          ),
        ],
      );
      textColor = scheme.onSurface;
    } else if (widget.group) {
      // The feed edge mask isolates the wallpaper from backdrop sampling.
      decoration = ShapeDecoration(
        color: light
            ? LunaColors.pureWhite.withValues(alpha: .66)
            : Theme.of(context).colorScheme.surface.withValues(alpha: .42),
        shape: StadiumBorder(
          side: BorderSide(
            color: ink.withValues(alpha: light ? .10 : .19),
            width: .85,
          ),
        ),
      );
      textColor = ink;
    } else {
      decoration = BoxDecoration(
        color: const Color(0xFF17171A),
        borderRadius: BorderRadius.circular(14),
        border: Border.all(color: const Color(0x2AFFFFFF), width: .85),
        boxShadow: const [
          BoxShadow(
            color: Color(0xD8000000),
            blurRadius: 7,
            spreadRadius: 1.4,
            offset: Offset(0, 1.5),
          ),
        ],
      );
      textColor = null;
    }
    final child = Container(
      padding: const EdgeInsets.symmetric(horizontal: 7.5, vertical: 3.5),
      decoration: decoration,
      child: Text(
        widget.emoji,
        textAlign: TextAlign.center,
        style: TextStyle(fontSize: 15.0, height: 1.05, color: textColor),
      ),
    );
    final motion = _motion;
    if (motion == null) {
      return _restingPop == 1.0 ? child : _buildMotion(child, _restingPop, 1.0);
    }
    return AnimatedBuilder(
      animation: motion,
      child: child,
      builder: (_, child) => _buildMotion(child!, _pop!.value, _sparkle!.value),
    );
  }

  Widget _buildMotion(Widget child, double pop, double sp) {
    final double v = pop.clamp(0.0, 1.32);
    final double opacity = (v / 0.38).clamp(0.0, 1.0);
    final double overshoot = (v - 1.0).clamp(-0.35, 0.32);
    // Cute chubby jelly squash-and-stretch during the spring settle.
    final double sx = (v + overshoot * 0.14).clamp(0.0, 1.38);
    final double sy = (v - overshoot * 0.10).clamp(0.0, 1.32);
    final double dy = -5.5 * (1.0 - v.clamp(0.0, 1.0));
    final double tilt = (1.0 - v.clamp(0.0, 1.0)) * -0.22 + overshoot * 0.18;

    return Stack(
      clipBehavior: Clip.none,
      alignment: Alignment.center,
      children: <Widget>[
        if (sp > 0.005 && sp < 0.995)
          Positioned.fill(
            child: IgnorePointer(
              child: CustomPaint(
                painter: _MinimalReactionSparklePainter(
                  progress: sp,
                  accentColor: LunaThemeScope.of(context).accentColor,
                ),
              ),
            ),
          ),
        FadeTransition(
          opacity: AlwaysStoppedAnimation<double>(opacity),
          child: Transform.translate(
            offset: Offset(0.0, dy),
            child: Transform.rotate(
              angle: tilt,
              child: Transform(
                alignment: Alignment.center,
                transform: Matrix4.diagonal3Values(sx, sy, 1.0),
                child: child,
              ),
            ),
          ),
        ),
      ],
    );
  }
}

/// Delicate minimalist burst (expanding whisper ring + 5 tiny pearl/accent dots
/// and 2 dainty 4-point twinkles) that dissolves cleanly in 580ms.
class _MinimalReactionSparklePainter extends CustomPainter {
  const _MinimalReactionSparklePainter({
    required this.progress,
    required this.accentColor,
  });

  final double progress;
  final Color accentColor;

  static const List<double> _angles = <double>[
    -2.55,
    -1.65,
    -0.75,
    0.35,
    1.95,
    2.85,
  ];
  static const List<double> _radii = <double>[
    21.0,
    25.0,
    22.0,
    19.0,
    20.0,
    23.0,
  ];

  @override
  void paint(Canvas canvas, Size size) {
    final Offset c = Offset(size.width * 0.5, size.height * 0.5);
    final double eased = Curves.easeOutQuart.transform(progress);
    final double fade = progress < 0.25
        ? (progress / 0.25)
        : (1.0 - ((progress - 0.25) / 0.75)).clamp(0.0, 1.0);
    if (fade <= 0.005) return;

    // Soft minimalist halo ring expanding outward.
    final double ringFade = (1.0 - progress).clamp(0.0, 1.0);
    if (ringFade > 0.02) {
      canvas.drawCircle(
        c,
        10.0 + 14.0 * eased,
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.0 * ringFade
          ..color = accentColor.withValues(alpha: 0.34 * ringFade)
          ..isAntiAlias = true,
      );
    }

    for (int i = 0; i < _angles.length; i++) {
      final double a = _angles[i];
      final double dist = 8.0 + _radii[i] * eased;
      final Offset p = c + Offset(math.cos(a) * dist, math.sin(a) * dist);
      final Color col = i.isEven
          ? accentColor.withValues(alpha: 0.85 * fade)
          : Color.fromRGBO(255, 255, 255, 0.75 * fade);

      if (i == 1 || i == 4) {
        // Dainty 4-point minimalist twinkle star.
        final double r = (3.4 - 1.2 * progress).clamp(0.8, 3.6);
        final Path star = Path()
          ..moveTo(p.dx, p.dy - r)
          ..quadraticBezierTo(p.dx, p.dy, p.dx + r, p.dy)
          ..quadraticBezierTo(p.dx, p.dy, p.dx, p.dy + r)
          ..quadraticBezierTo(p.dx, p.dy, p.dx - r, p.dy)
          ..quadraticBezierTo(p.dx, p.dy, p.dx, p.dy - r)
          ..close();
        canvas.drawPath(
          star,
          Paint()
            ..color = col
            ..isAntiAlias = true,
        );
      } else {
        final double dotR = (2.1 - 0.9 * progress).clamp(0.6, 2.2);
        canvas.drawCircle(
          p,
          dotR,
          Paint()
            ..color = col
            ..isAntiAlias = true,
        );
      }
    }
  }

  @override
  bool shouldRepaint(covariant _MinimalReactionSparklePainter oldDelegate) =>
      oldDelegate.progress != progress ||
      oldDelegate.accentColor != accentColor;
}
