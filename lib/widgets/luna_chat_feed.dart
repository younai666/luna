import 'dart:async';
import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart' show DragStartBehavior;
import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';

import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/models/luna_group_mentions.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/widgets/luna_action_capsule.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_composer_drawer.dart'
    show lunaComposerBottomSpacing;
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_photo_actions.dart';
import 'package:luna/widgets/luna_photo_viewer.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_reply_excerpt.dart';
import 'package:luna/widgets/luna_soft_scroll_edges.dart';

part 'chat_feed/luna_feed_groups.dart';
part 'chat_feed/luna_group_feed_interactions.dart';
part 'chat_feed/luna_message_bubble.dart';
part 'chat_feed/luna_message_selection.dart';
part 'chat_feed/luna_message_photos.dart';
part 'luna_swipe_to_reply.dart';

typedef LunaGroupSpeaker = ({String name, String avatarPath});
typedef LunaGroupAvatarActions = ({
  VoidCallback onOpen,
  VoidCallback? onMention,
  bool Function()? onPat,
});

class LunaGroupFeedController
    extends ValueNotifier<({int count, bool mentionsUser})> {
  LunaGroupFeedController() : super((count: 0, mentionsUser: false));

  _LunaChatFeedState? _feed;

  void jumpToLatest() => _feed?._jumpToLatest();

  Future<void> jumpToMessage(String id) async {
    await _feed?._jumpToReplySource(id);
  }
}

/// Minimalist OLED-black conversation feed sitting behind Luna's floating
/// Liquid Glass top controls and bottom typing bar.
///
/// Features:
/// - Natural top-down message stacking starting below the floating header,
///   with an 8-stop cubic-eased `ShaderMask(BlendMode.dstIn)` pure-alpha edge
///   dissolve at both top and bottom edges so messages melt cleanly into
///   `#000000` with zero blurry smudge dots, zero cut lines, and zero leak
///   below the typing bar.
/// - Deep velvet wine-red (`#470125`) user capsules (right) and warm candlelit
///   charcoal (`#23262E`) Luna AI capsules (left), zero muddy shadow
///   halos, zero avatars, and sparse centered timestamps.
/// - Physical spring-driven user send launch rising upward from the typing bar
///   with organic droplet scale morph.
/// - Calm, crisp WeChat-style bottom-left pop-in for Luna AI replies.
/// - Renders existing conversations without replaying bubble entrances.
class LunaChatFeed extends StatefulWidget {
  const LunaChatFeed({
    super.key,
    required this.conversationId,
    required this.messages,
    this.inputBarHeightListenable,
    this.drawerHeightListenable,
    this.suppressNextEntranceAnimation = false,
    this.conversationEntryMessageId,
    this.pendingRecallMessageId,
    this.characterDisplayName = '',
    this.groupSpeakerFor,
    this.groupAvatarActionsFor,
    this.groupUserName,
    this.firstUnreadMessageId,
    this.groupReactionNameFor,
    this.groupController,
    this.onReply,
    this.onRetry,
    this.replyPreviewVisible = false,
    this.localNow = DateTime.now,
  });

  final String? conversationId;
  final List<LunaChatMessage> messages;
  final ValueListenable<double>? inputBarHeightListenable;
  final ValueListenable<double>? drawerHeightListenable;
  final bool suppressNextEntranceAnimation;

  /// The bubble that initiated a new conversation from the blank feed.
  final String? conversationEntryMessageId;
  final String? pendingRecallMessageId;

  /// Display name of the character associated with this conversation.
  final String characterDisplayName;
  final LunaGroupSpeaker Function(LunaChatMessage)? groupSpeakerFor;
  final LunaGroupAvatarActions? Function(LunaChatMessage)?
  groupAvatarActionsFor;
  final String? groupUserName;
  final String? firstUnreadMessageId;
  final String Function(String)? groupReactionNameFor;
  final LunaGroupFeedController? groupController;
  final ValueChanged<String>? onReply;
  final ValueChanged<String>? onRetry;
  final bool replyPreviewVisible;

  @visibleForTesting
  final DateTime Function() localNow;

  static const Duration recallMotion = Duration(milliseconds: 280);

  static const Key feedListKey = Key('luna_chat_feed');
  static const Key copyCapsuleKey = Key('luna_ai_copy_capsule');
  static const Key replyCapsuleKey = Key('luna_reply_capsule');
  static const Key selectAllCapsuleKey = Key('luna_ai_select_all_capsule');
  static const Key selectionStartHandleKey = Key('luna_ai_sel_start_handle');
  static const Key selectionEndHandleKey = Key('luna_ai_sel_end_handle');

  static Key userBubbleKey(String messageId) => Key('luna_msg_user_$messageId');
  static Key retryButtonKey(String messageId) =>
      Key('luna_retry_reply_$messageId');
  static Key replyLinkKey(String messageId) =>
      Key('luna_reply_link_$messageId');
  static Key replyHighlightKey(String messageId) =>
      Key('luna_reply_highlight_$messageId');
  static Key aiBubbleKey(String messageId) => Key('luna_msg_ai_$messageId');
  static Key recalledBubbleKey(String messageId) =>
      Key('luna_msg_recalled_$messageId');
  static Key reactionBadgeKey(String messageId) =>
      Key('luna_msg_reaction_$messageId');

  @override
  State<LunaChatFeed> createState() => _LunaChatFeedState();
}

class _LunaChatFeedState extends State<LunaChatFeed>
    with SingleTickerProviderStateMixin, WidgetsBindingObserver {
  static const double _defaultInputBarHeight = 56.0;
  static const double _bottomFeedClearance = 34.0;
  static const double _topControlsClearance = 104.0;
  static const int _rampSamples = 8;
  static const double _composerEdgeLeadDp = 36.0;
  static const Duration _groupMotion = Duration(milliseconds: 160);

  final ScrollController _scrollController = ScrollController();
  final GlobalKey _viewportKey = GlobalKey();
  final GlobalKey _sliverKey = GlobalKey();
  _FeedLayoutMeta? _feedMeta;
  late DateTime _localDay;
  Timer? _midnightTimer;
  double _feedTopPadding = 0;
  double _feedBottomPadding = 0;
  String _checkedWallpaperPath = '';
  bool _hasCustomChatWallpaper = false;
  int _quoteJumpGeneration = 0;
  bool _jumpingToQuote = false;
  String? _highlightedQuoteSource;
  Timer? _quoteHighlightTimer;
  final Set<String> _freshMessageIds = <String>{};
  final Set<String> _freshReactionIds = <String>{};
  late final AnimationController _switchController;
  late final CurvedAnimation _switchOpacity;

  ui.FragmentProgram? _softEdgeProgram;
  ui.FragmentShader? _softEdgeHShader;
  ui.FragmentShader? _softEdgeVShader;
  _SoftEdgeGeometry? _softEdgeKey;
  (ui.ImageFilter, ui.ImageFilter)? _softEdgeFilters;
  (double, double, double, Color)? _scrimKey;
  List<Widget> _solidScrims = const [];

  double _lastKeyboardInset = 0.0;
  double _lastVisibleBarHeight = _defaultInputBarHeight;
  bool _pendingScrollReset = false;
  bool _pendingScrollToBottom = false;
  bool _pendingInstantKeyboardFollow = false;
  bool _followExpandingFeed = false;
  bool _isProgrammaticScroll = false;
  bool _scrollAdjustmentScheduled = false;
  bool _metricScrollScheduled = false;
  bool _catchUpUpdateScheduled = false;
  final _unseenGroupMessages = <String, bool>{};

  String? _selectingMessageId;
  TextSelection _initialSelection = const TextSelection.collapsed(offset: 0);
  double? _selectingTextWidth;
  int _selectionSessionId = 0;

  @override
  void initState() {
    super.initState();
    widget.groupController?._feed = this;
    WidgetsBinding.instance.addObserver(this);
    final now = widget.localNow();
    _localDay = DateUtils.dateOnly(now);
    _scheduleMidnight(now);
    LunaRustBridge.appearanceConfig.addListener(_handleAppearanceChanged);
    _syncWallpaperAvailability(
      LunaRustBridge.appearanceConfig.value.chatBgImagePath,
    );
    _switchController = AnimationController(
      vsync: this,
      value: widget.messages.isEmpty ? 1.0 : 0.0,
      duration: const Duration(milliseconds: 240),
    );
    _switchOpacity = CurvedAnimation(
      parent: _switchController,
      curve: Curves.easeOutCubic,
    );
    if (widget.firstUnreadMessageId case final id?) {
      _revealUnreadBoundary(id);
    } else if (widget.messages.isNotEmpty) {
      _pendingScrollReset = true;
      _scheduleScrollAdjustment();
    }
    _initSoftEdgeShader(LiquidGlassShaderCache.softEdgeCached);
    if (_softEdgeProgram == null) {
      LiquidGlassShaderCache.loadSoftEdge().then((ui.FragmentProgram? p) {
        if (mounted && p != null) {
          setState(() => _initSoftEdgeShader(p));
        }
      });
    }
  }

  void _initSoftEdgeShader(ui.FragmentProgram? program) {
    if (program == null || _softEdgeProgram == program) return;
    _softEdgeProgram = program;
    _softEdgeKey = null;
    _softEdgeFilters = null;
    _softEdgeHShader?.dispose();
    _softEdgeVShader?.dispose();
    _softEdgeHShader = program.fragmentShader();
    _softEdgeVShader = program.fragmentShader();
  }

  @override
  void didUpdateWidget(covariant LunaChatFeed oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.groupController != widget.groupController) {
      oldWidget.groupController?._feed = null;
      widget.groupController?._feed = this;
    }
    if (!identical(oldWidget.messages, widget.messages)) {
      _feedMeta = null;
    }
    final bool conversationChanged =
        oldWidget.conversationId != widget.conversationId;
    final String? entryMessageId = widget.conversationEntryMessageId;
    final bool enteringFromBlank =
        conversationChanged &&
        oldWidget.conversationId == null &&
        oldWidget.messages.isEmpty;
    final bool newConversation =
        enteringFromBlank &&
        entryMessageId != null &&
        widget.messages.isNotEmpty &&
        widget.messages.first.id == entryMessageId;
    final bool openedHistory = conversationChanged && !newConversation;
    final bool silentHydration =
        widget.suppressNextEntranceAnimation &&
        !oldWidget.suppressNextEntranceAnimation;

    if (widget.messages.isEmpty) _clearGroupCatchUp();
    _freshMessageIds.clear();
    _freshReactionIds.clear();
    if (newConversation && !silentHydration) {
      _freshMessageIds.add(entryMessageId);
    } else if (!conversationChanged &&
        !silentHydration &&
        !identical(oldWidget.messages, widget.messages)) {
      _findFreshMessages(oldWidget.messages);
    }

    if (openedHistory || silentHydration) {
      _clearGroupCatchUp();
      _quoteJumpGeneration++;
      _jumpingToQuote = false;
      _highlightedQuoteSource = null;
      _quoteHighlightTimer?.cancel();
      _selectingMessageId = null;
      _pendingScrollReset = true;
      _pendingScrollToBottom = false;
      _pendingInstantKeyboardFollow = false;
      _followExpandingFeed = false;
      _switchController.value = 0.0;
    } else if (_freshMessageIds.isNotEmpty) {
      final group = widget.groupController != null;
      if (!_jumpingToQuote &&
          (group
              ? _canFollowNewReply && _unseenGroupMessages.isEmpty
              : widget.messages.last.isUser || _canFollowNewReply)) {
        _pendingScrollToBottom = true;
        _pendingInstantKeyboardFollow = false;
        _followExpandingFeed = true;
      } else if (group) {
        final previousPosition = oldWidget.messages.lastOrNull?.groupPosition;
        final changed = widget.messages.reversed.takeWhile(
          (message) =>
              previousPosition == null ||
              (message.groupPosition ?? 0) > previousPosition,
        );
        for (final message in changed) {
          if (!message.isUser && _freshMessageIds.contains(message.id)) {
            _unseenGroupMessages[message.id] = message.mentionsUser;
          }
        }
        _reportGroupCatchUp();
      }
    }

    if (_pendingScrollReset || _pendingScrollToBottom) {
      _scheduleScrollAdjustment();
    }
    final unreadId = widget.firstUnreadMessageId;
    if (unreadId != null && oldWidget.firstUnreadMessageId != unreadId) {
      _revealUnreadBoundary(unreadId);
    }
  }

  void _revealUnreadBoundary(String id) {
    _pendingScrollReset = false;
    _pendingScrollToBottom = false;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && widget.firstUnreadMessageId == id) {
        unawaited(_jumpToReplySource(id, unreadEntry: true));
      }
    });
  }

  void _jumpToLatest() {
    _quoteJumpGeneration++;
    _jumpingToQuote = false;
    _switchController.forward();
    _clearGroupCatchUp();
    _pendingScrollToBottom = true;
    _followExpandingFeed = true;
    _scheduleScrollAdjustment();
    WidgetsBinding.instance.ensureVisualUpdate();
  }

  void _clearGroupCatchUp() {
    if (_unseenGroupMessages.isEmpty) return;
    _unseenGroupMessages.clear();
    _reportGroupCatchUp();
  }

  void _reportGroupCatchUp() {
    if (widget.groupController == null || _catchUpUpdateScheduled) return;
    _catchUpUpdateScheduled = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _catchUpUpdateScheduled = false;
      if (!mounted) return;
      widget.groupController?.value = (
        count: _unseenGroupMessages.length,
        mentionsUser: _unseenGroupMessages.containsValue(true),
      );
    });
    WidgetsBinding.instance.ensureVisualUpdate();
  }

  bool get _canFollowNewReply {
    if (!_scrollController.hasClients) return true;
    final position = _scrollController.position;
    if (!position.hasContentDimensions) return true;
    if (widget.groupController != null) {
      return (_isProgrammaticScroll && _followExpandingFeed) ||
          (!position.isScrollingNotifier.value && position.extentAfter <= 16);
    }
    return (!position.isScrollingNotifier.value || _isProgrammaticScroll) &&
        position.maxScrollExtent - position.pixels <= 120.0;
  }

  void _findFreshMessages(List<LunaChatMessage> previous) {
    final List<LunaChatMessage> current = widget.messages;
    int start = 0;
    int previousEnd = previous.length;
    int currentEnd = current.length;
    while (start < previousEnd &&
        start < currentEnd &&
        identical(previous[start], current[start])) {
      start++;
    }
    while (previousEnd > start &&
        currentEnd > start &&
        identical(previous[previousEnd - 1], current[currentEnd - 1])) {
      previousEnd--;
      currentEnd--;
    }
    if (start == currentEnd) return;

    // The usual updates append bubbles or replace one message in place.
    // Index a changed span only when its IDs move relative to each other.
    Map<String, LunaChatMessage>? previousById;
    for (int index = start; index < currentEnd; index++) {
      final LunaChatMessage message = current[index];
      LunaChatMessage? before;
      if (previousById != null) {
        before = previousById[message.id];
      } else if (index < previousEnd) {
        before = previous[index];
        if (before.id != message.id) {
          previousById = <String, LunaChatMessage>{
            for (int i = start; i < previousEnd; i++)
              previous[i].id: previous[i],
          };
          before = previousById[message.id];
        }
      }
      if (before == null) _freshMessageIds.add(message.id);
      if (message.isRecalled && message.id == _selectingMessageId) {
        _selectingMessageId = null;
      }
      if ((message.hasReaction &&
              before?.reactionEmoji != message.reactionEmoji) ||
          (message.hasGroupReactions &&
              !mapEquals(before?.groupReactions, message.groupReactions))) {
        _freshReactionIds.add(message.id);
      }
    }
  }

  int? _indexOfMessage(String id) {
    return _layoutMetaFor(widget.messages).indexById[id];
  }

  RenderBox? _laidOutMessage(RenderSliverList sliver, int index) {
    for (
      RenderBox? child = sliver.firstChild;
      child != null;
      child = sliver.childAfter(child)
    ) {
      if (sliver.indexOf(child) == index) return child;
    }
    return null;
  }

  Future<void> _jumpToReplySource(String id, {bool unreadEntry = false}) async {
    final sliver = _sliverKey.currentContext?.findRenderObject();
    if (sliver is! RenderSliverList || !_scrollController.hasClients) return;
    final position = _scrollController.position;
    final int? index = _indexOfMessage(id);
    if (index == null) return;

    final generation = ++_quoteJumpGeneration;
    final bool reduceMotion = MediaQuery.disableAnimationsOf(context);
    _jumpingToQuote = true;
    _followExpandingFeed = false;
    _pendingScrollToBottom = false;
    _pendingInstantKeyboardFollow = false;
    _dismissAiBubbleSelection();
    bool stillJumping() => mounted && generation == _quoteJumpGeneration;
    double inRange(double offset) =>
        offset.clamp(position.minScrollExtent, position.maxScrollExtent);

    try {
      RenderBox? row = _laidOutMessage(sliver, index);
      if (row == null && !reduceMotion) {
        await _switchController
            .animateTo(
              0.08,
              duration: const Duration(milliseconds: 95),
              curve: Curves.easeOut,
            )
            .orCancel;
        if (!stillJumping()) return;
      }
      // Distant history is lazy. Get close using the measured rows, then use
      // the target's actual geometry for the visible part of the transition.
      for (int attempt = 0; row == null && attempt < 8; attempt++) {
        final first = sliver.firstChild;
        final last = sliver.lastChild;
        if (first == null || last == null) return;
        final firstIndex = sliver.indexOf(first);
        final lastIndex = sliver.indexOf(last);
        final firstOffset = sliver.childScrollOffset(first)!;
        final lastOffset = sliver.childScrollOffset(last)! + last.size.height;
        final averageHeight =
            (lastOffset - firstOffset) / (lastIndex - firstIndex + 1);
        final estimate =
            firstOffset + (index - firstIndex + 0.5) * averageHeight;
        final viewportCenter =
            (position.viewportDimension +
                _feedTopPadding -
                _feedBottomPadding) *
            0.5;
        final target = inRange(estimate + _feedTopPadding - viewportCenter);
        if ((target - position.pixels).abs() < 0.5) break;
        position.jumpTo(target);
        await WidgetsBinding.instance.endOfFrame;
        if (!stillJumping()) return;
        row = _laidOutMessage(sliver, index);
      }
      if (row == null) return;
      final revealedTop = RenderAbstractViewport.of(row)
          .getOffsetToReveal(row, 0)
          .offset;
      final available = math.max(
        1.0,
        position.viewportDimension - _feedTopPadding - _feedBottomPadding,
      );
      final alignment = unreadEntry
          ? 0.0
          : math.max(0.0, available - row.size.height) * 0.5;
      final target = inRange(revealedTop - _feedTopPadding - alignment);
      if (!reduceMotion) _switchController.forward();
      if ((target - position.pixels).abs() >= 0.5) {
        if (reduceMotion) {
          position.jumpTo(target);
        } else {
          await position.animateTo(
            target,
            duration: const Duration(milliseconds: 265),
            curve: Curves.easeInOutCubic,
          );
        }
      }
      if (!stillJumping() || unreadEntry) return;
      _quoteHighlightTimer?.cancel();
      setState(() => _highlightedQuoteSource = id);
      _quoteHighlightTimer = Timer(const Duration(milliseconds: 840), () {
        if (mounted) setState(() => _highlightedQuoteSource = null);
      });
    } on TickerCanceled {
      // The conversation changed while the distant reposition was in progress.
    } finally {
      if (stillJumping()) {
        _jumpingToQuote = false;
        if (_switchController.value != 1) _switchController.forward();
      }
    }
  }

  void _scheduleScrollAdjustment() {
    if (_scrollAdjustmentScheduled) return;
    _scrollAdjustmentScheduled = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _scrollAdjustmentScheduled = false;
      if (!mounted || !_scrollController.hasClients) {
        _pendingScrollReset = false;
        _pendingScrollToBottom = false;
        _pendingInstantKeyboardFollow = false;
        return;
      }
      if (_jumpingToQuote) return;
      final ScrollPosition position = _scrollController.position;
      final double maxExtent = position.maxScrollExtent;

      if (_pendingScrollReset) {
        _pendingScrollToBottom = false;
        _pendingInstantKeyboardFollow = false;
        if ((position.pixels - maxExtent).abs() > 0.5) {
          // The lazy list refines its extent once the last rows are laid out.
          // Keep entry hidden until the viewport reaches the settled end.
          _scrollController.jumpTo(maxExtent);
          _scheduleScrollAdjustment();
        } else {
          _pendingScrollReset = false;
          _switchController.value = 1.0;
        }
        return;
      }

      if (_pendingInstantKeyboardFollow) {
        _pendingInstantKeyboardFollow = false;
        _pendingScrollToBottom = false;
        if (maxExtent > 0.0 && (maxExtent - position.pixels) > 0.5) {
          _scrollController.jumpTo(maxExtent);
        }
        return;
      }

      if (_pendingScrollToBottom) {
        _pendingScrollToBottom = false;
        if (maxExtent > 0.0 && (maxExtent - position.pixels) > 0.5) {
          _isProgrammaticScroll = true;
          _scrollController
              .animateTo(
                maxExtent,
                duration: const Duration(milliseconds: 280),
                curve: Curves.easeOutCubic,
              )
              .whenComplete(() {
                _isProgrammaticScroll = false;
                if (!mounted ||
                    !_scrollController.hasClients ||
                    !_followExpandingFeed) {
                  return;
                }
                final double latestMax =
                    _scrollController.position.maxScrollExtent;
                if (latestMax > 0.0 &&
                    (latestMax - _scrollController.offset) > 0.5) {
                  _scrollController.animateTo(
                    latestMax,
                    duration: const Duration(milliseconds: 160),
                    curve: Curves.easeOutCubic,
                  );
                }
              });
        }
      }
    });
  }

  bool _handleScrollNotification(Notification notification) {
    if (widget.groupController != null &&
        notification is ScrollNotification &&
        notification.depth == 0 &&
        !_jumpingToQuote &&
        notification.metrics.extentAfter <= 12) {
      _clearGroupCatchUp();
    }
    if (notification is ScrollStartNotification &&
        notification.dragDetails != null) {
      if (_pendingScrollReset) {
        _pendingScrollReset = false;
        _switchController.value = 1.0;
      }
      if (_jumpingToQuote) {
        _quoteJumpGeneration++;
        _jumpingToQuote = false;
        _switchController.forward();
      }
      _followExpandingFeed = false;
      if (widget.groupController != null) _pendingScrollToBottom = false;
      if (_selectingMessageId != null) {
        setState(() => _selectingMessageId = null);
      }
    } else if (notification is ScrollMetricsNotification &&
        notification.depth == 0 &&
        _followExpandingFeed &&
        !_isProgrammaticScroll) {
      final double maxExtent = notification.metrics.maxScrollExtent;
      final double pixels = notification.metrics.pixels;
      if (maxExtent > 0.0 &&
          (maxExtent - pixels) > 0.5 &&
          (maxExtent - pixels) <= 140.0 &&
          !_metricScrollScheduled) {
        _metricScrollScheduled = true;
        WidgetsBinding.instance.addPostFrameCallback((_) {
          _metricScrollScheduled = false;
          if (!mounted ||
              !_scrollController.hasClients ||
              !_followExpandingFeed ||
              _isProgrammaticScroll) {
            return;
          }
          final double target = _scrollController.position.maxScrollExtent;
          if (target > 0.0 && (target - _scrollController.offset) > 0.5) {
            _scrollController.jumpTo(target);
          }
        });
      }
    }
    return false;
  }

  void _handleAppearanceChanged() {
    _syncWallpaperAvailability(
      LunaRustBridge.appearanceConfig.value.chatBgImagePath,
    );
    setState(() {});
  }

  void _syncWallpaperAvailability(String path) {
    if (_checkedWallpaperPath == path) return;
    _checkedWallpaperPath = path;
    if (path.isEmpty) {
      if (_hasCustomChatWallpaper) {
        if (mounted) {
          setState(() => _hasCustomChatWallpaper = false);
        } else {
          _hasCustomChatWallpaper = false;
        }
      }
      return;
    }
    File(path).exists().then((bool exists) {
      if (!mounted || _checkedWallpaperPath != path) return;
      if (_hasCustomChatWallpaper != exists) {
        setState(() => _hasCustomChatWallpaper = exists);
      }
    });
  }

  void _scheduleMidnight(DateTime now) {
    _midnightTimer?.cancel();
    final nextMidnight = DateTime(now.year, now.month, now.day + 1);
    _midnightTimer = Timer(nextMidnight.difference(now), _refreshLocalDay);
  }

  void _refreshLocalDay() {
    final now = widget.localNow();
    final today = DateUtils.dateOnly(now);
    if (_localDay != today) {
      setState(() {
        _localDay = today;
        _feedMeta = null;
      });
    }
    _scheduleMidnight(now);
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) _refreshLocalDay();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    widget.groupController?._feed = null;
    _midnightTimer?.cancel();
    LunaRustBridge.appearanceConfig.removeListener(_handleAppearanceChanged);
    _quoteHighlightTimer?.cancel();
    _switchOpacity.dispose();
    _switchController.dispose();
    _softEdgeHShader?.dispose();
    _softEdgeVShader?.dispose();
    _scrollController.dispose();
    super.dispose();
  }

  void _beginAiBubbleSelection({
    required String messageId,
    required TextSelection selection,
    required double textWidth,
  }) {
    HapticFeedback.mediumImpact();
    setState(() {
      _selectingMessageId = messageId;
      _initialSelection = selection;
      _selectingTextWidth = textWidth;
      _selectionSessionId++;
    });
  }

  void _dismissAiBubbleSelection() {
    if (_selectingMessageId == null) return;
    setState(() => _selectingMessageId = null);
  }

  @override
  Widget build(BuildContext context) {
    final List<LunaChatMessage> messages = widget.messages;
    final _FeedLayoutMeta meta = _layoutMetaFor(messages);
    final AppearanceConfigDto appearance =
        LunaRustBridge.appearanceConfig.value;
    final Color canvas =
        LunaBackdropStyle.solidColorOf(context) ??
        Color(appearance.chatBgColor);
    final bool reduceMotion = MediaQuery.disableAnimationsOf(context);
    final Duration groupMotion = reduceMotion ? Duration.zero : _groupMotion;
    final Widget rows = _buildRows(
      messages,
      meta,
      canvas,
      reduceMotion,
      groupMotion,
    );
    final Widget listView = FadeTransition(
      // The edge effect can reparent the viewport without replacing it.
      key: _viewportKey,
      opacity: _switchOpacity,
      child: NotificationListener<Notification>(
        onNotification: _handleScrollNotification,
        child: CustomScrollView(
          key: LunaChatFeed.feedListKey,
          controller: _scrollController,
          reverse: false,
          keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
          physics: messages.isEmpty
              ? const NeverScrollableScrollPhysics()
              : const BouncingScrollPhysics(
                  parent: AlwaysScrollableScrollPhysics(),
                ),
          slivers: [
            _withComposerGeometry(
              onGeometry: _updateScrollGeometry,
              child: rows,
              builder: (context, geometry, child) => SliverPadding(
                padding: EdgeInsets.fromLTRB(
                  16,
                  geometry.safeTop + _topControlsClearance,
                  16,
                  geometry.barBottomSpacing +
                      geometry.barHeight +
                      _bottomFeedClearance,
                ),
                sliver: child,
              ),
            ),
          ],
        ),
      ),
    );
    return _withComposerGeometry(
      child: listView,
      builder: (context, geometry, child) => LayoutBuilder(
        builder: (context, constraints) => messages.isEmpty
            ? child
            : _buildEdges(
                viewportHeight: constraints.maxHeight,
                geometry: geometry,
                canvas: canvas,
                child: child,
              ),
      ),
    );
  }

  Widget _withComposerGeometry({
    required Widget child,
    required Widget Function(BuildContext, _ComposerGeometry, Widget) builder,
    void Function(_ComposerGeometry)? onGeometry,
  }) {
    return Builder(
      builder: (context) {
        final safe = MediaQuery.viewPaddingOf(context);
        final keyboard = MediaQuery.viewInsetsOf(context).bottom;
        return AnimatedBuilder(
          animation: Listenable.merge([
            widget.inputBarHeightListenable,
            widget.drawerHeightListenable,
          ]),
          child: child,
          builder: (context, content) {
            final drawer = widget.drawerHeightListenable?.value ?? 0.0;
            final geometry = (
              safeTop: safe.top,
              keyboardInset: math.max(keyboard, drawer),
              barBottomSpacing: lunaComposerBottomSpacing(
                safe.bottom,
                keyboard,
                drawer,
              ),
              barHeight:
                  widget.inputBarHeightListenable?.value ??
                  _defaultInputBarHeight,
            );
            onGeometry?.call(geometry);
            return builder(context, geometry, content!);
          },
        );
      },
    );
  }

  void _updateScrollGeometry(_ComposerGeometry geometry) {
    final keyboardInset = geometry.keyboardInset;
    final canFollowGeometry =
        widget.groupController == null ||
        (_unseenGroupMessages.isEmpty && _canFollowNewReply);
    if (!_jumpingToQuote &&
        canFollowGeometry &&
        keyboardInset > _lastKeyboardInset + 1.0) {
      final position = _scrollController.position;
      _followExpandingFeed = true;
      if (!position.hasContentDimensions || position.extentAfter <= 120.0) {
        _pendingInstantKeyboardFollow = true;
      } else {
        _pendingScrollToBottom = true;
      }
      _scheduleScrollAdjustment();
    }
    _lastKeyboardInset = keyboardInset;
    final visibleBarHeight = geometry.barHeight;
    if (!_jumpingToQuote &&
        canFollowGeometry &&
        visibleBarHeight > _lastVisibleBarHeight + 1.0 &&
        widget.messages.isNotEmpty &&
        (!widget.replyPreviewVisible || _canFollowNewReply)) {
      _pendingScrollToBottom = true;
      _followExpandingFeed = true;
      _scheduleScrollAdjustment();
    }
    _lastVisibleBarHeight = visibleBarHeight;
    _feedTopPadding = geometry.safeTop + _topControlsClearance;
    _feedBottomPadding =
        geometry.barBottomSpacing + visibleBarHeight + _bottomFeedClearance;
  }

  Widget _buildEdges({
    required double viewportHeight,
    required _ComposerGeometry geometry,
    required Color canvas,
    required Widget child,
  }) {
    final safeTop = geometry.safeTop;
    final barTop =
        (viewportHeight - geometry.barBottomSpacing - geometry.barHeight).clamp(
          0.0,
          viewportHeight,
        );
    if (!_hasCustomChatWallpaper &&
        _softEdgeHShader != null &&
        _softEdgeVShader != null &&
        ui.ImageFilter.isShaderFilterSupported &&
        viewportHeight * 0.45 >= safeTop + 12.0) {
      final double barBottom = (barTop + geometry.barHeight).clamp(
        barTop + 1.0,
        viewportHeight,
      );
      final key = (
        height: viewportHeight,
        safeTop: safeTop,
        barTop: barTop,
        barBottom: barBottom,
        canvas: canvas,
      );
      if (_softEdgeKey != key) {
        _softEdgeFilters = _configureSoftEdges(key);
        _softEdgeKey = key;
      }
      final (horizontal, vertical) = _softEdgeFilters!;
      return LunaSoftEdgePass(
        filter: vertical,
        child: LunaSoftEdgePass(
          filter: horizontal,
          child: ColoredBox(color: canvas, child: child),
        ),
      );
    }
    if (_hasCustomChatWallpaper) {
      return ShaderMask(
        blendMode: BlendMode.dstIn,
        shaderCallback: (bounds) => _buildEdgeDissolveShader(
          bounds: bounds,
          safeTop: safeTop,
          barTop: barTop,
        ),
        child: child,
      );
    }
    return _buildSolidEdgeScrims(
      viewportHeight: viewportHeight,
      safeTop: safeTop,
      barTop: barTop,
      canvas: canvas,
      child: child,
    );
  }

  (ui.ImageFilter, ui.ImageFilter) _configureSoftEdges(_SoftEdgeGeometry key) {
    final height = key.height;
    final safeTop = key.safeTop;
    final barTop = key.barTop;
    final topCrisp = (safeTop + 100.0).clamp(safeTop + 12.0, height * 0.45);
    final botCrisp = (barTop - _composerEdgeLeadDp).clamp(
      topCrisp + 1.0,
      height - 1.0,
    );
    final legacyBotCrisp = (barTop - 52.0).clamp(topCrisp + 1.0, height - 1.0);
    final invHeight = 1.0 / height;

    ui.ImageFilter pass(ui.FragmentShader shader, double axisX, double axisY) {
      shader
        ..setFloat(2, height)
        ..setFloat(3, safeTop * invHeight)
        ..setFloat(4, topCrisp * invHeight)
        ..setFloat(5, botCrisp * invHeight)
        ..setFloat(6, barTop * invHeight)
        ..setFloat(7, key.barBottom * invHeight)
        ..setFloat(8, axisX)
        ..setFloat(9, axisY)
        ..setFloat(10, axisY)
        ..setFloat(11, legacyBotCrisp * invHeight)
        ..setFloat(12, key.canvas.r)
        ..setFloat(13, key.canvas.g)
        ..setFloat(14, key.canvas.b);
      return ui.ImageFilter.shader(shader);
    }

    return (
      pass(_softEdgeHShader!, 1.0, 0.0),
      pass(_softEdgeVShader!, 0.0, 1.0),
    );
  }

  Widget _buildSolidEdgeScrims({
    required double viewportHeight,
    required double safeTop,
    required double barTop,
    required Color canvas,
    required Widget child,
  }) {
    if (viewportHeight < 25.0) return child;
    final key = (viewportHeight, safeTop, barTop, canvas);
    if (key != _scrimKey) {
      _solidScrims = _solidEdgeScrims(viewportHeight, safeTop, barTop, canvas);
      _scrimKey = key;
    }
    return Stack(fit: StackFit.expand, children: [child, ..._solidScrims]);
  }

  static List<Widget> _solidEdgeScrims(
    double viewportHeight,
    double safeTop,
    double barTop,
    Color canvas,
  ) {
    final double topZeroY = (safeTop + 34.0).clamp(0.0, viewportHeight * 0.44);
    final double topFullY = (safeTop + 88.0).clamp(
      topZeroY + 1.0,
      viewportHeight * 0.48,
    );
    final double botFullY = (barTop - 30.0).clamp(
      topFullY + 1.0,
      viewportHeight - 1.0,
    );
    final double botZeroY = (barTop + 4.0).clamp(
      botFullY + 1.0,
      viewportHeight,
    );

    final List<Color> topColors = <Color>[canvas, canvas];
    final List<double> topStops = <double>[0.0, topZeroY / topFullY];
    for (int i = 1; i < _rampSamples; i++) {
      final double t = i / _rampSamples;
      final double eased = 1.0 - t * t * (3.0 - 2.0 * t);
      topStops.add(ui.lerpDouble(topZeroY, topFullY, t)! / topFullY);
      topColors.add(canvas.withValues(alpha: eased));
    }
    topStops.add(1.0);
    topColors.add(canvas.withValues(alpha: 0.0));

    final double botSpan = viewportHeight - botFullY;
    final List<Color> botColors = <Color>[canvas.withValues(alpha: 0.0)];
    final List<double> botStops = <double>[0.0];
    for (int i = 1; i < _rampSamples; i++) {
      final double t = i / _rampSamples;
      final double eased = t * t * (3.0 - 2.0 * t);
      botStops.add(
        (ui.lerpDouble(botFullY, botZeroY, t)! - botFullY) / botSpan,
      );
      botColors.add(canvas.withValues(alpha: eased));
    }
    botStops.add((botZeroY - botFullY) / botSpan);
    botColors.add(canvas);
    botStops.add(1.0);
    botColors.add(canvas);

    return [
      Positioned(
        top: 0,
        left: 0,
        right: 0,
        height: topFullY,
        child: IgnorePointer(
          child: DecoratedBox(
            decoration: BoxDecoration(
              gradient: LinearGradient(
                begin: Alignment.topCenter,
                end: Alignment.bottomCenter,
                colors: topColors,
                stops: topStops,
              ),
            ),
          ),
        ),
      ),
      Positioned(
        top: botFullY,
        left: 0,
        right: 0,
        height: botSpan,
        child: IgnorePointer(
          child: DecoratedBox(
            decoration: BoxDecoration(
              gradient: LinearGradient(
                begin: Alignment.topCenter,
                end: Alignment.bottomCenter,
                colors: botColors,
                stops: botStops,
              ),
            ),
          ),
        ),
      ),
    ];
  }

  /// Smooth 8-stop cubic-eased pure-alpha edge dissolve across both the top
  /// header (`0..safeTop+34dp` -> `safeTop+88dp`) and bottom typing bar
  /// (`barTop-30dp` -> `barTop+4dp`), melting messages into `#000000` with
  /// zero blurry smudge dots, zero cut lines, and zero leak below the bar.
  ui.Shader _buildEdgeDissolveShader({
    required Rect bounds,
    required double safeTop,
    required double barTop,
  }) {
    final double h = bounds.height;
    if (h < 25.0) {
      return const LinearGradient(
        colors: <Color>[Color(0xFFFFFFFF), Color(0xFFFFFFFF)],
        tileMode: ui.TileMode.clamp,
      ).createShader(bounds);
    }

    final double topZeroY = (safeTop + 34.0).clamp(0.0, h * 0.44);
    final double topFullY = (safeTop + 88.0).clamp(topZeroY + 1.0, h * 0.48);
    final double botFullY = (barTop - 30.0).clamp(topFullY + 1.0, h - 1.0);
    final double botZeroY = (barTop + 4.0).clamp(botFullY + 1.0, h);

    final List<Color> colors = <Color>[];
    final List<double> stops = <double>[];

    void addStop(double y, double alpha) {
      final double clampedY = (y / h).clamp(0.0, 1.0);
      final double monotonicStop = stops.isEmpty
          ? clampedY
          : math.max(stops.last, clampedY);
      stops.add(monotonicStop);
      colors.add(Color.fromRGBO(0, 0, 0, alpha.clamp(0.0, 1.0)));
    }

    addStop(0.0, 0.0);
    addStop(topZeroY, 0.0);
    for (int i = 1; i < _rampSamples; i++) {
      final double t = i / _rampSamples;
      final double eased = t * t * (3.0 - 2.0 * t);
      addStop(ui.lerpDouble(topZeroY, topFullY, t)!, eased);
    }
    addStop(topFullY, 1.0);
    addStop(botFullY, 1.0);
    for (int i = 1; i < _rampSamples; i++) {
      final double t = i / _rampSamples;
      final double eased = 1.0 - t * t * (3.0 - 2.0 * t);
      addStop(ui.lerpDouble(botFullY, botZeroY, t)!, eased);
    }
    addStop(botZeroY, 0.0);
    addStop(h, 0.0);

    return LinearGradient(
      begin: Alignment.topCenter,
      end: Alignment.bottomCenter,
      colors: colors,
      stops: stops,
      tileMode: ui.TileMode.clamp,
    ).createShader(bounds);
  }
}

typedef _ComposerGeometry = ({
  double safeTop,
  double keyboardInset,
  double barBottomSpacing,
  double barHeight,
});

typedef _SoftEdgeGeometry = ({
  double height,
  double safeTop,
  double barTop,
  double barBottom,
  Color canvas,
});
