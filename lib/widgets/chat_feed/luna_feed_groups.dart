part of '../luna_chat_feed.dart';

extension _LunaFeedRows on _LunaChatFeedState {
  static const int _groupWindowMs = Duration.millisecondsPerMinute;
  static const int _timeSeparatorGapMs = 20 * Duration.millisecondsPerMinute;
  static const double _groupSpacing = 4.0;
  static const double _separateSpacing = 14.0;
  static const double _reactionClearance = 16.0;

  _FeedLayoutMeta _layoutMetaFor(List<LunaChatMessage> messages) {
    final _FeedLayoutMeta? cached = _feedMeta;
    if (cached != null && identical(cached.messages, messages)) {
      return cached;
    }
    final int count = messages.length;
    final Map<String, int> indexById = <String, int>{};
    final Map<String, String> lastFailedByGroup = <String, String>{};
    final Uint8List groupFlags = Uint8List(count);
    final List<String?> separatorLabels = List<String?>.filled(count, null);

    int? firstDatedIndex;
    int? lastDatedIdx;
    DateTime? lastDatedTime;
    for (int i = 0; i < count; i++) {
      final LunaChatMessage msg = messages[i];
      indexById[msg.id] = i;
      final String? failedGroup = msg.failedReplyGroupId;
      if (failedGroup != null) {
        lastFailedByGroup[failedGroup] = msg.id;
      }
      if (i > 0 && _canGroup(messages[i - 1], msg)) {
        groupFlags[i] |= _FeedLayoutMeta.joinsPrevBit;
        groupFlags[i - 1] |= _FeedLayoutMeta.joinsNextBit;
      }
      final int? sentAtMs = msg.sentAtMs;
      if (sentAtMs != null) {
        firstDatedIndex ??= i;
        final DateTime time = DateTime.fromMillisecondsSinceEpoch(sentAtMs);
        final int? previousMs = i > 0 ? messages[i - 1].sentAtMs : null;
        if (previousMs == null) {
          if (i == firstDatedIndex) {
            separatorLabels[i] = _formatSeparator(time);
          }
        } else {
          final DateTime previousTime = lastDatedIdx == i - 1
              ? lastDatedTime!
              : DateTime.fromMillisecondsSinceEpoch(previousMs);
          if (sentAtMs - previousMs >= _timeSeparatorGapMs ||
              !DateUtils.isSameDay(time, previousTime)) {
            separatorLabels[i] = _formatSeparator(time);
          }
        }
        lastDatedIdx = i;
        lastDatedTime = time;
      }
    }

    final _FeedLayoutMeta built = _FeedLayoutMeta(
      messages: messages,
      indexById: indexById,
      lastFailedByGroup: lastFailedByGroup,
      groupFlags: groupFlags,
      separatorLabels: separatorLabels,
    );
    _feedMeta = built;
    return built;
  }

  static bool _canGroup(LunaChatMessage first, LunaChatMessage second) {
    if (first.isSystemEvent ||
        second.isSystemEvent ||
        first.sender != second.sender ||
        (!first.isUser && first.senderCardId != second.senderCardId) ||
        first.isRecalled ||
        second.isRecalled ||
        first.hasPhotos ||
        second.hasPhotos ||
        first.hasSticker ||
        second.hasSticker ||
        !first.hasText ||
        !second.hasText) {
      return false;
    }
    if (!first.isUser &&
        first.replyGroupId != null &&
        first.replyGroupId == second.replyGroupId) {
      return true;
    }
    return _withinGroupWindow(first, second);
  }

  static bool _withinGroupWindow(
    LunaChatMessage first,
    LunaChatMessage second,
  ) {
    final int? firstTime = first.sentAtMs;
    final int? secondTime = second.sentAtMs;
    if (firstTime == null || secondTime == null) return false;
    final int elapsed = secondTime - firstTime;
    return elapsed >= 0 && elapsed <= _groupWindowMs;
  }

  static BorderRadius _bubbleRadius({
    required bool isUser,
    required bool joinsPrevious,
    required bool joinsNext,
  }) {
    const Radius full = Radius.circular(22.0);
    const Radius attached = Radius.circular(8.0);
    final Radius top = joinsPrevious ? attached : full;
    final Radius bottom = joinsNext ? attached : full;
    return BorderRadius.only(
      topLeft: isUser ? full : top,
      topRight: isUser ? top : full,
      bottomLeft: isUser ? full : bottom,
      bottomRight: isUser ? bottom : full,
    );
  }

  // This separator can change when the preceding page appears. Keep its
  // height on the negative side of the viewport, outside the anchored page.
  Widget _historyBoundary(_FeedLayoutMeta meta, Color canvas) {
    final joined =
        (meta.groupFlags[_earlierRows] & _FeedLayoutMeta.joinsPrevBit) != 0;
    return SliverToBoxAdapter(
      child: Padding(
        padding: EdgeInsets.only(
          top: _earlierRows == 0
              ? 0
              : joined
              ? _groupSpacing
              : _separateSpacing,
        ),
        child: _withTimeSeparator(
          timeLabel: meta.separatorLabels[_earlierRows],
          unreadBoundary: false,
          canvas: canvas,
          child: const SizedBox.shrink(),
        ),
      ),
    );
  }

  Widget _buildRows(
    List<LunaChatMessage> messages,
    _FeedLayoutMeta meta,
    Color feedCanvasColor,
    bool reduceMotion,
    Duration groupMotion, {
    bool earlier = false,
  }) => SliverList.builder(
    key: earlier ? _earlierKey : _sliverKey,
    itemCount: earlier ? _earlierRows : messages.length - _earlierRows,
    addAutomaticKeepAlives: false,
    itemBuilder: (BuildContext context, int row) {
      final index = earlier ? _earlierRows - 1 - row : _earlierRows + row;
      final LunaChatMessage message = messages[index];
      final replyId = message.replyToMessageId;
      final sourceIndex = replyId == null ? null : meta.indexById[replyId];
      final rawSource = sourceIndex == null && replyId != null
          ? widget.earlierQuote?.call(replyId)
          : sourceIndex != null && sourceIndex < index
          ? messages[sourceIndex]
          : null;
      final replySource =
          rawSource?.isUser == true && widget.groupUserName != null
          ? rawSource!.copyWith(senderName: widget.groupUserName)
          : rawSource;
      final canRetry =
          meta.lastFailedByGroup[message.failedReplyGroupId] == message.id;
      final int flags = meta.groupFlags[index];
      final unreadBoundary = message.id == widget.firstUnreadMessageId;
      final bool joinsPrevious =
          !unreadBoundary && (flags & _FeedLayoutMeta.joinsPrevBit) != 0;
      final bool joinsNext =
          (flags & _FeedLayoutMeta.joinsNextBit) != 0 &&
          messages[index + 1].id != widget.firstUnreadMessageId;
      final continuesSpeaker =
          !unreadBoundary &&
          index > 0 &&
          widget.groupSpeakerFor != null &&
          !message.isUser &&
          !message.isSystemEvent &&
          !messages[index - 1].isSystemEvent &&
          !messages[index - 1].isRecalled &&
          !messages[index - 1].isUser &&
          messages[index - 1].senderCardId == message.senderCardId &&
          _withinGroupWindow(messages[index - 1], message);
      final atCenter = _paged && index == _earlierRows;
      final double topSpacing = index == 0 || atCenter
          ? 0.0
          : (joinsPrevious || continuesSpeaker
                ? _groupSpacing
                : _separateSpacing);
      final double bottomSpacing =
          !message.isRecalled &&
              (message.hasReaction || message.hasGroupReactions)
          ? (widget.groupSpeakerFor == null ? _reactionClearance : 4.0)
          : 0.0;
      // Consume lazy entrances once, even if a row scrolls away.
      final bool freshMessage = _freshMessageIds.remove(message.id);
      final bool freshReaction = _freshReactionIds.remove(message.id);
      final bool animate = !reduceMotion && !message.isRecalled;
      final bool allowsSelection =
          !message.isRecalled &&
          !message.isSystemEvent &&
          message.id != widget.pendingRecallMessageId;
      final bool isSelecting =
          allowsSelection && _selectingMessageId == message.id;
      final speaker = message.isUser || message.isSystemEvent
          ? null
          : widget.groupSpeakerFor?.call(message);

      return _AnimatedMessageBubble(
        key: ValueKey<String>(message.id),
        index: index,
        isUser: message.isUser,
        isSticker: message.hasSticker,
        isSystemEvent: message.isSystemEvent,
        animateEntrance: animate && freshMessage,
        child: _GroupTransition<EdgeInsets>(
          duration: groupMotion,
          value: EdgeInsets.only(top: topSpacing, bottom: bottomSpacing),
          lerp: (a, b, t) => EdgeInsets.lerp(a, b, t)!,
          builder: (_, padding, child) =>
              Padding(padding: padding, child: child),
          child: _withTimeSeparator(
            timeLabel: atCenter ? null : meta.separatorLabels[index],
            unreadBoundary: unreadBoundary,
            canvas: feedCanvasColor,
            child: _withGroupSpeaker(
              message: message,
              speaker: speaker,
              showIdentity: !(message.isUser
                  ? joinsPrevious
                  : continuesSpeaker),
              groupMotion: groupMotion,
              child: _LunaMessageBubble(
                message: message,
                isGroupChat: widget.groupSpeakerFor != null,
                characterDisplayName:
                    speaker?.name ?? widget.characterDisplayName,
                borderRadius: _bubbleRadius(
                  isUser: message.isUser,
                  joinsPrevious: joinsPrevious,
                  joinsNext: joinsNext,
                ),
                groupMotion: groupMotion,
                groupReactionNameFor: widget.groupReactionNameFor,
                animateReaction: animate && freshReaction,
                isSelecting: isSelecting,
                selectionSessionId: _selectionSessionId,
                initialSelection: isSelecting
                    ? _initialSelection
                    : const TextSelection.collapsed(offset: 0),
                lockedTextWidth: isSelecting ? _selectingTextWidth : null,
                onLongPressSelect: allowsSelection && message.hasText
                    ? (TextSelection sel, double measuredWidth) =>
                          _beginAiBubbleSelection(
                            messageId: message.id,
                            selection: sel,
                            textWidth: measuredWidth,
                          )
                    : null,
                onDismissSelection: _dismissAiBubbleSelection,
                replySource: replySource,
                onReply: allowsSelection && widget.onReply != null
                    ? () => widget.onReply?.call(message.id)
                    : null,
                onRetry: canRetry && widget.onRetry != null
                    ? () => widget.onRetry!(message.id)
                    : null,
                onJumpToReplySource: replySource == null
                    ? null
                    : () => _jumpToReplySource(replySource.id),
                highlightGeneration: message.id == _highlightedQuoteSource
                    ? _quoteJumpGeneration
                    : null,
              ),
            ),
          ),
        ),
      );
    },
  );

  Widget _withGroupSpeaker({
    required LunaChatMessage message,
    required LunaGroupSpeaker? speaker,
    required bool showIdentity,
    required Duration groupMotion,
    required Widget child,
  }) {
    final bool onWallpaper =
        _hasCustomChatWallpaper || LunaBackdropStyle.hasWallpaperOf(context);
    final Color ink = LunaBackdropStyle.pageForegroundOf(context);
    Widget label(String name, double left, double right) => Padding(
      padding: EdgeInsets.only(left: left, right: right, bottom: 4),
      child: Text(
        name,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: TextStyle(
          color: ink.withValues(alpha: onWallpaper ? 0.90 : 0.78),
          fontSize: 12,
          fontWeight: FontWeight.w500,
          height: 1.2,
          shadows: onWallpaper
              ? const <Shadow>[Shadow(color: Color(0xCC000000), blurRadius: 4)]
              : null,
        ),
      ),
    );
    if (speaker == null) {
      final userName = widget.groupUserName;
      if (!message.isUser || userName == null || !showIdentity) return child;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.end,
        children: [label(userName, 0, 3), child],
      );
    }
    final showAvatar = showIdentity && !message.isRecalled;
    final actions = showAvatar
        ? widget.groupAvatarActionsFor?.call(message)
        : null;
    final avatar = LunaCharacterAvatar(
      cardId: message.senderCardId ?? '',
      displayName: speaker.name,
      avatarPath: speaker.avatarPath,
      size: 34,
      adaptiveMonogram: true,
    );
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        AnimatedSize(
          duration: groupMotion,
          curve: LunaGlassMotion.ease,
          alignment: Alignment.topLeft,
          child: SizedBox(
            width: message.isRecalled ? 0 : 42,
            child: showAvatar
                ? Padding(
                    padding: const EdgeInsets.only(top: 2, right: 8),
                    child: actions == null
                        ? avatar
                        : _GroupAvatarGesture(
                            key: ValueKey('luna_group_avatar_${message.id}'),
                            label: speaker.name,
                            actions: actions,
                            child: avatar,
                          ),
                  )
                : null,
          ),
        ),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              LunaGlassReveal(
                child: showAvatar
                    ? Align(
                        alignment: Alignment.centerLeft,
                        child: label(speaker.name, 3, 0),
                      )
                    : null,
              ),
              child,
            ],
          ),
        ),
      ],
    );
  }

  Widget _withTimeSeparator({
    required String? timeLabel,
    required bool unreadBoundary,
    required Color canvas,
    required Widget child,
  }) {
    if (timeLabel == null && !unreadBoundary) return child;
    final onWallpaper =
        _hasCustomChatWallpaper || LunaBackdropStyle.hasWallpaperOf(context);
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
        LunaThemeScope.maybeOf(context) != null;
    final Color separatorColor = onWallpaper
        ? const Color(0xFFEAEAEF)
        : isStandard
        ? prism.Theme.of(context).colorScheme.onSurfaceVariant
        : (canvas.computeLuminance() > 0.45
              ? const Color(0xFF716C66)
              : const Color(0xFF8D8C94));
    final Color unreadColor = onWallpaper
        ? const Color(0xFFEAEAEF)
        : isStandard
        ? prism.Theme.of(context).colorScheme.onSurfaceVariant
        : LunaBackdropStyle.pageForegroundOf(context).withValues(alpha: .55);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (timeLabel != null)
          Semantics(
            container: true,
            child: Padding(
              padding: const EdgeInsets.only(top: 4, bottom: 11),
              child: Text(
                timeLabel,
                textAlign: TextAlign.center,
                style: TextStyle(
                  color: separatorColor,
                  fontSize: 12,
                  fontWeight: FontWeight.w500,
                  height: 1.25,
                  shadows: onWallpaper
                      ? const [Shadow(color: Color(0xE6000000), blurRadius: 4)]
                      : null,
                ),
              ),
            ),
          ),
        if (unreadBoundary)
          Padding(
            padding: const EdgeInsets.only(top: 4, bottom: 12),
            child: Text(
              '以下为新消息',
              textAlign: TextAlign.center,
              style: TextStyle(
                color: unreadColor,
                fontSize: 12,
                fontWeight: FontWeight.w500,
                height: 1.25,
                shadows: onWallpaper
                    ? const [Shadow(color: Color(0xE6000000), blurRadius: 4)]
                    : null,
              ),
            ),
          ),
        child,
      ],
    );
  }

  String _formatSeparator(DateTime time) {
    final today = _localDay;
    final yesterday = DateTime(today.year, today.month, today.day - 1);
    final minutes = time.minute.toString().padLeft(2, '0');
    if (DateUtils.isSameDay(time, today) ||
        DateUtils.isSameDay(time, yesterday)) {
      final date = DateUtils.isSameDay(time, today) ? '今天' : '昨天';
      final hour = (time.hour + 11) % 12 + 1;
      final period = time.hour < 12 ? '上午' : '下午';
      return '$date $hour:$minutes $period';
    }
    final year = time.year == today.year ? '' : '${time.year}年';
    final hour = time.hour.toString().padLeft(2, '0');
    return '$year${time.month}月${time.day}日 $hour:$minutes';
  }
}

class _FeedLayoutMeta {
  const _FeedLayoutMeta({
    required this.messages,
    required this.indexById,
    required this.lastFailedByGroup,
    required this.groupFlags,
    required this.separatorLabels,
  });

  static const int joinsPrevBit = 1 << 0;
  static const int joinsNextBit = 1 << 1;

  final List<LunaChatMessage> messages;
  final Map<String, int> indexById;
  final Map<String, String> lastFailedByGroup;
  final Uint8List groupFlags;
  final List<String?> separatorLabels;
}

class _GroupTransition<T extends Object> extends StatefulWidget {
  const _GroupTransition({
    required this.value,
    required this.duration,
    required this.lerp,
    required this.builder,
    this.child,
  });

  final T value;
  final Duration duration;
  final T Function(T, T, double) lerp;
  final ValueWidgetBuilder<T> builder;
  final Widget? child;

  @override
  State<_GroupTransition<T>> createState() => _GroupTransitionState<T>();
}

class _GroupTransitionState<T extends Object> extends State<_GroupTransition<T>>
    with TickerProviderStateMixin {
  (T, AnimationController)? _motion;
  late T _target = widget.value;

  T get _current {
    final motion = _motion;
    if (motion == null) return _target;
    final (begin, controller) = motion;
    return widget.lerp(
      begin,
      _target,
      Curves.easeOutCubic.transform(controller.value),
    );
  }

  @override
  void didUpdateWidget(covariant _GroupTransition<T> oldWidget) {
    super.didUpdateWidget(oldWidget);
    _motion?.$2.duration = widget.duration;
    if (_target == widget.value) return;
    final begin = _current;
    _target = widget.value;
    if (widget.duration == Duration.zero) {
      _releaseMotion();
      return;
    }
    final controller =
        _motion?.$2 ??
        (AnimationController(vsync: this, duration: widget.duration)
          ..addListener(_rebuild));
    _motion = (begin, controller);
    controller.forward(from: 0).whenComplete(() {
      if (mounted &&
          identical(_motion?.$2, controller) &&
          !controller.isAnimating) {
        _releaseMotion();
      }
    });
  }

  void _rebuild() => setState(() {});

  void _releaseMotion() {
    _motion?.$2.dispose();
    _motion = null;
  }

  @override
  void dispose() {
    _releaseMotion();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) =>
      widget.builder(context, _current, widget.child);
}

class _AnimatedMessageBubble extends StatefulWidget {
  const _AnimatedMessageBubble({
    super.key,
    required this.index,
    required this.isUser,
    required this.isSticker,
    this.isSystemEvent = false,
    required this.animateEntrance,
    required this.child,
  });

  final int index;
  final bool isUser;
  final bool isSticker;
  final bool isSystemEvent;
  final bool animateEntrance;
  final Widget child;

  @override
  State<_AnimatedMessageBubble> createState() => _AnimatedMessageBubbleState();
}

class _AnimatedMessageBubbleState extends State<_AnimatedMessageBubble>
    with SingleTickerProviderStateMixin {
  static const Duration _aiDuration = Duration(milliseconds: 260);
  static const SpringDescription _userLaunchSpring = SpringDescription(
    mass: 1.0,
    stiffness: 250.0,
    damping: 24.0,
  );
  static const Tolerance _userSpringTolerance = Tolerance(
    distance: 0.003,
    velocity: 0.01,
  );

  AnimationController? _controller;
  Animation<double>? _opacity;

  @override
  void initState() {
    super.initState();
    if (!widget.animateEntrance) return;
    final controller = widget.isUser
        ? AnimationController.unbounded(vsync: this)
        : AnimationController(vsync: this, duration: _aiDuration);
    _controller = controller;
    _opacity =
        (widget.isUser
                ? const _BubbleEntranceOpacity(0.25)
                : const _BubbleEntranceOpacity(0.55))
            .animate(controller);
    final animation = widget.isUser
        ? controller.animateWith(
            SpringSimulation(
              _userLaunchSpring,
              0.0,
              1.0,
              1.4,
              tolerance: _userSpringTolerance,
            ),
          )
        : controller.forward();
    animation.whenComplete(() {
      if (!mounted) return;
      setState(() {
        _controller = null;
        _opacity = null;
      });
      controller.dispose();
    });
  }

  @override
  void dispose() {
    _controller?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final controller = _controller;
    if (controller == null) return widget.child;

    return FadeTransition(
      opacity: _opacity!,
      child: AnimatedBuilder(
        animation: controller,
        child: widget.child,
        builder: (context, child) {
          if (widget.isUser) {
            final double rawT = controller.value.clamp(0.0, 1.08);
            final double launchOffsetY = widget.isSticker
                ? 24.0
                : (widget.index < 3 ? 140.0 : 72.0);
            final double dx = (widget.isSticker ? 4.0 : 14.0) * (1.0 - rawT);
            final double dy = launchOffsetY * (1.0 - rawT);
            final double scaleX = widget.isSticker
                ? .92 + .08 * rawT
                : .76 + .24 * rawT;
            final double scaleY = widget.isSticker ? scaleX : .66 + .34 * rawT;
            return Transform(
              alignment: Alignment.bottomRight,
              transform: Matrix4.diagonal3Values(scaleX, scaleY, 1.0)
                ..setTranslationRaw(dx, dy, 0.0),
              child: child,
            );
          }

          final double t = controller.value.clamp(0.0, 1.0);
          final double eased = Curves.easeOutQuart.transform(t);
          if (widget.isSystemEvent) {
            return Transform.translate(
              offset: Offset(0, (1 - eased) * 5),
              child: child,
            );
          }
          final double dx = -18.0 * (1.0 - eased);
          final double dy = 10.0 * (1.0 - eased);
          final double scale = 0.90 + 0.10 * eased;
          return Transform(
            alignment: Alignment.bottomLeft,
            transform: Matrix4.diagonal3Values(scale, scale, 1.0)
              ..setTranslationRaw(dx, dy, 0.0),
            child: child,
          );
        },
      ),
    );
  }
}

class _BubbleEntranceOpacity extends Animatable<double> {
  const _BubbleEntranceOpacity(this.rampEnd);

  final double rampEnd;

  @override
  double transform(double t) => (t / rampEnd).clamp(0.0, 1.0);
}
