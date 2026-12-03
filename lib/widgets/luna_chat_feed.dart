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
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/widgets/luna_action_capsule.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_photo_actions.dart';
import 'package:luna/widgets/luna_photo_viewer.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_reply_excerpt.dart';

part 'luna_swipe_to_reply.dart';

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
    this.suppressNextEntranceAnimation = false,
    this.conversationEntryMessageId,
    this.pendingRecallMessageId,
    this.characterDisplayName = '',
    this.onReply,
    this.onRetry,
    this.replyPreviewVisible = false,
    this.localNow = DateTime.now,
  });

  final String? conversationId;
  final List<LunaChatMessage> messages;
  final ValueListenable<double>? inputBarHeightListenable;
  final bool suppressNextEntranceAnimation;

  /// The bubble that initiated a new conversation from the blank feed.
  final String? conversationEntryMessageId;
  final String? pendingRecallMessageId;

  /// Display name of the character associated with this conversation.
  final String characterDisplayName;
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
  static const int _groupWindowMs = Duration.millisecondsPerMinute;
  static const int _timeSeparatorGapMs = 20 * Duration.millisecondsPerMinute;
  static const double _groupSpacing = 4.0;
  static const double _separateSpacing = 14.0;
  static const double _reactionClearance = 16.0;
  static const Duration _groupMotion = Duration(milliseconds: 160);

  final ScrollController _scrollController = ScrollController();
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

  String? _selectingMessageId;
  TextSelection _initialSelection = const TextSelection.collapsed(offset: 0);
  double? _selectingTextWidth;
  int _selectionSessionId = 0;

  @override
  void initState() {
    super.initState();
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
      value: 1.0,
      duration: const Duration(milliseconds: 240),
    );
    _switchOpacity = CurvedAnimation(
      parent: _switchController,
      curve: Curves.easeOutCubic,
    );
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
    // Keep the pre-existing scroll position rule when opening a conversation
    // from the blank canvas, without replaying its history animations.
    final bool switchedConversation = conversationChanged && !enteringFromBlank;
    final bool silentHydration =
        widget.suppressNextEntranceAnimation &&
        !oldWidget.suppressNextEntranceAnimation;

    _freshMessageIds.clear();
    _freshReactionIds.clear();
    if (newConversation && !silentHydration) {
      _freshMessageIds.add(entryMessageId);
    } else if (!conversationChanged &&
        !silentHydration &&
        !identical(oldWidget.messages, widget.messages)) {
      _findFreshMessages(oldWidget.messages);
    }

    if (switchedConversation || silentHydration) {
      _quoteJumpGeneration++;
      _jumpingToQuote = false;
      _highlightedQuoteSource = null;
      _quoteHighlightTimer?.cancel();
      _selectingMessageId = null;
      _pendingScrollReset = true;
      _pendingScrollToBottom = false;
      _pendingInstantKeyboardFollow = false;
      _followExpandingFeed = false;
      if (switchedConversation) {
        _switchController.forward(from: 0.0);
      }
    } else if (!_jumpingToQuote &&
        _freshMessageIds.isNotEmpty &&
        (widget.messages.last.isUser || _canFollowNewReply)) {
      _pendingScrollToBottom = true;
      _pendingInstantKeyboardFollow = false;
      _followExpandingFeed = true;
    }

    if (_pendingScrollReset || _pendingScrollToBottom) {
      _scheduleScrollAdjustment();
    }
  }

  bool get _canFollowNewReply {
    if (!_scrollController.hasClients) return true;
    final position = _scrollController.position;
    if (!position.hasContentDimensions) return true;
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
      if (message.hasReaction &&
          before?.reactionEmoji != message.reactionEmoji) {
        _freshReactionIds.add(message.id);
      }
    }
  }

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

  Future<void> _jumpToReplySource(String id) async {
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
      final target = inRange(
        revealedTop -
            _feedTopPadding -
            math.max(0.0, available - row.size.height) * 0.5,
      );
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
      if (!stillJumping()) return;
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
        _pendingScrollReset = false;
        _pendingScrollToBottom = false;
        _pendingInstantKeyboardFollow = false;
        final double target = maxExtent > 0.0 ? maxExtent : 0.0;
        if ((position.pixels - target).abs() > 0.5) {
          _scrollController.jumpTo(target);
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
    if (notification is ScrollStartNotification &&
        notification.dragDetails != null) {
      if (_jumpingToQuote) {
        _quoteJumpGeneration++;
        _jumpingToQuote = false;
        _switchController.forward();
      }
      _followExpandingFeed = false;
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
    if (messages.isEmpty) return listView;
    return _withComposerGeometry(
      child: listView,
      builder: (context, geometry, child) => LayoutBuilder(
        builder: (context, constraints) => _buildEdges(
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
        final safe = MediaQuery.paddingOf(context);
        final keyboard = MediaQuery.viewInsetsOf(context).bottom;
        Widget buildWithHeight(
          BuildContext context,
          double height,
          Widget? child,
        ) {
          final geometry = (
            safeTop: safe.top,
            keyboardInset: keyboard,
            barBottomSpacing: math.max(safe.bottom + 20.0, keyboard + 12.0),
            barHeight: height,
          );
          onGeometry?.call(geometry);
          return builder(context, geometry, child!);
        }

        final listenable = widget.inputBarHeightListenable;
        return listenable == null
            ? buildWithHeight(context, _defaultInputBarHeight, child)
            : ValueListenableBuilder<double>(
                valueListenable: listenable,
                builder: buildWithHeight,
                child: child,
              );
      },
    );
  }

  void _updateScrollGeometry(_ComposerGeometry geometry) {
    final keyboardInset = geometry.keyboardInset;
    if (!_jumpingToQuote && keyboardInset > _lastKeyboardInset + 1.0) {
      final bool wasNearBottom =
          !_scrollController.hasClients ||
          (_scrollController.position.maxScrollExtent -
                  _scrollController.offset) <=
              120.0;
      _followExpandingFeed = true;
      if (wasNearBottom) {
        _pendingInstantKeyboardFollow = true;
      } else {
        _pendingScrollToBottom = true;
      }
      _scheduleScrollAdjustment();
    }
    _lastKeyboardInset = keyboardInset;
    final visibleBarHeight = geometry.barHeight;
    if (!_jumpingToQuote &&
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

  static bool _canGroup(LunaChatMessage? first, LunaChatMessage? second) {
    if (first == null ||
        second == null ||
        first.sender != second.sender ||
        first.isRecalled ||
        second.isRecalled ||
        first.hasPhotos ||
        second.hasPhotos ||
        !first.hasText ||
        !second.hasText) {
      return false;
    }
    if (!first.isUser &&
        first.replyGroupId != null &&
        first.replyGroupId == second.replyGroupId) {
      return true;
    }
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

  Widget _buildRows(
    List<LunaChatMessage> messages,
    _FeedLayoutMeta meta,
    Color feedCanvasColor,
    bool reduceMotion,
    Duration groupMotion,
  ) => SliverList.builder(
    key: _sliverKey,
    itemCount: messages.length,
    addAutomaticKeepAlives: false,
    itemBuilder: (BuildContext context, int index) {
      final LunaChatMessage message = messages[index];
      final replyId = message.replyToMessageId;
      final sourceIndex = replyId == null ? null : meta.indexById[replyId];
      final LunaChatMessage? replySource =
          sourceIndex != null && sourceIndex < index
          ? messages[sourceIndex]
          : null;
      final canRetry =
          meta.lastFailedByGroup[message.failedReplyGroupId] == message.id;
      final int flags = meta.groupFlags[index];
      final bool joinsPrevious = (flags & _FeedLayoutMeta.joinsPrevBit) != 0;
      final bool joinsNext = (flags & _FeedLayoutMeta.joinsNextBit) != 0;
      final double topSpacing = index == 0
          ? 0.0
          : (joinsPrevious ? _groupSpacing : _separateSpacing);
      final double bottomSpacing = !message.isRecalled && message.hasReaction
          ? _reactionClearance
          : 0.0;
      // Consume lazy entrances once, even if a row scrolls away.
      final bool freshMessage = _freshMessageIds.remove(message.id);
      final bool freshReaction = _freshReactionIds.remove(message.id);
      final bool animate = !reduceMotion && !message.isRecalled;
      final bool allowsSelection =
          !message.isRecalled && message.id != widget.pendingRecallMessageId;
      final bool isSelecting =
          allowsSelection && _selectingMessageId == message.id;

      return _AnimatedMessageBubble(
        key: ValueKey<String>(message.id),
        index: index,
        isUser: message.isUser,
        animateEntrance: animate && freshMessage,
        child: _GroupTransition<EdgeInsets>(
          duration: groupMotion,
          value: EdgeInsets.only(top: topSpacing, bottom: bottomSpacing),
          lerp: (a, b, t) => EdgeInsets.lerp(a, b, t)!,
          builder: (_, padding, child) =>
              Padding(padding: padding, child: child),
          child: _withTimeSeparator(
            timeLabel: meta.separatorLabels[index],
            canvas: feedCanvasColor,
            child: _LunaMessageBubble(
              message: message,
              characterDisplayName: widget.characterDisplayName,
              borderRadius: _bubbleRadius(
                isUser: message.isUser,
                joinsPrevious: joinsPrevious,
                joinsNext: joinsNext,
              ),
              groupMotion: groupMotion,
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
      );
    },
  );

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
      return _SoftEdgePass(
        filter: vertical,
        child: _SoftEdgePass(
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
  Widget _withTimeSeparator({
    required String? timeLabel,
    required Color canvas,
    required Widget child,
  }) {
    if (timeLabel == null) return child;
    final onWallpaper = _hasCustomChatWallpaper;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Semantics(
          container: true,
          child: Padding(
            padding: const EdgeInsets.only(top: 4, bottom: 11),
            child: Text(
              timeLabel,
              textAlign: TextAlign.center,
              style: TextStyle(
                color: onWallpaper
                    ? const Color(0xFFE0E0E4)
                    : canvas.computeLuminance() > 0.45
                    ? const Color(0xFF716C66)
                    : const Color(0xFF8D8C94),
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

class _SoftEdgePass extends SingleChildRenderObjectWidget {
  const _SoftEdgePass({required this.filter, required super.child});

  final ui.ImageFilter filter;

  @override
  _RenderSoftEdgePass createRenderObject(BuildContext context) =>
      _RenderSoftEdgePass(filter);

  @override
  void updateRenderObject(
    BuildContext context,
    _RenderSoftEdgePass renderObject,
  ) {
    renderObject.filter = filter;
  }
}

class _RenderSoftEdgePass extends RenderProxyBox {
  _RenderSoftEdgePass(this._filter);

  ui.ImageFilter _filter;

  set filter(ui.ImageFilter value) {
    if (identical(value, _filter)) return;
    _filter = value;
    markNeedsCompositedLayerUpdate();
  }

  @override
  bool get alwaysNeedsCompositing => child != null;

  @override
  bool get isRepaintBoundary => alwaysNeedsCompositing;

  @override
  OffsetLayer updateCompositedLayer({
    required covariant _SoftEdgeLayer? oldLayer,
  }) {
    return (oldLayer ?? _SoftEdgeLayer())..filter = _filter;
  }
}

class _SoftEdgeLayer extends ImageFilterLayer {
  ui.ImageFilter? _filter;

  @override
  ui.ImageFilter? get imageFilter => _filter;

  set filter(ui.ImageFilter value) {
    if (identical(value, _filter)) return;
    _filter = value;
    // Shader filter equality only compares shader identity. An updated filter
    // snapshots new uniforms and must produce a fresh engine layer.
    engineLayer = null;
    markNeedsAddToScene();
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
    required this.animateEntrance,
    required this.child,
  });

  final int index;
  final bool isUser;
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
            final double launchOffsetY = widget.index < 3 ? 140.0 : 72.0;
            final double dx = 14.0 * (1.0 - rawT);
            final double dy = launchOffsetY * (1.0 - rawT);
            final double scaleX = 0.76 + 0.24 * rawT;
            final double scaleY = 0.66 + 0.34 * rawT;
            return Transform(
              alignment: Alignment.bottomRight,
              transform: Matrix4.diagonal3Values(scaleX, scaleY, 1.0)
                ..setTranslationRaw(dx, dy, 0.0),
              child: child,
            );
          }

          final double t = controller.value.clamp(0.0, 1.0);
          final double eased = Curves.easeOutQuart.transform(t);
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

class _LunaMessageBubble extends StatefulWidget {
  const _LunaMessageBubble({
    required this.message,
    required this.characterDisplayName,
    required this.borderRadius,
    required this.groupMotion,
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
  final String characterDisplayName;
  final BorderRadius borderRadius;
  final Duration groupMotion;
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
  ({String text, BorderRadius radius, double height})? _outgoingRecall;

  @override
  void didUpdateWidget(covariant _LunaMessageBubble oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.message.isRecalled || !widget.message.isRecalled) return;
    final previousBox = context.findRenderObject();
    if (widget.groupMotion != Duration.zero &&
        previousBox is RenderBox &&
        previousBox.hasSize) {
      _outgoingRecall = (
        text: oldWidget.message.text,
        radius: oldWidget.borderRadius,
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
    Color borderColor,
  ) {
    final foreground = LunaBackdropStyle.pageForegroundOf(context);
    final name = widget.characterDisplayName.trim();
    const action = '撤回了一条消息';
    final style = _bubbleTextStyle.copyWith(
      fontSize: 14.0,
      height: 1.25,
      letterSpacing: 0.0,
      color: foreground.withValues(alpha: 0.63),
    );
    final notice = Align(
      alignment: Alignment.topCenter,
      child: _withReplyHighlight(
        BorderRadius.circular(99),
        DecoratedBox(
          key: LunaChatFeed.recalledBubbleKey(widget.message.id),
          decoration: BoxDecoration(
            color: foreground.withAlpha(0x14),
            border: Border.all(color: foreground.withAlpha(0x24), width: 0.6),
            borderRadius: BorderRadius.circular(99.0),
          ),
          child: Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: 10.0,
              vertical: 4.0,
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
        child: _textBubbleFrame(
          maxWidth: maxWidth,
          color: bubbleColor,
          border: Border.all(color: borderColor, width: 0.6),
          radius: outgoing.radius,
          child: Text(
            outgoing.text,
            textWidthBasis: TextWidthBasis.longestLine,
            style: _bubbleTextStyle.copyWith(
              color: LunaColors.onFill(bubbleColor),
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
                    alignment: Alignment.topLeft,
                    child: FadeTransition(
                      opacity: AlwaysStoppedAnimation<double>(1.0 - fadeOut),
                      child: Transform.scale(
                        alignment: Alignment.topLeft,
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

  Widget _textBubbleFrame({
    Key? key,
    required double maxWidth,
    required Color color,
    required Border border,
    required BorderRadius? radius,
    required Widget? child,
  }) => Container(
    key: key,
    constraints: BoxConstraints(maxWidth: maxWidth),
    padding: const EdgeInsets.symmetric(horizontal: 16.0, vertical: 11.0),
    decoration: BoxDecoration(
      color: color,
      border: border,
      borderRadius: radius,
    ),
    child: child,
  );

  static const TextStyle _bubbleTextStyle = TextStyle(
    fontSize: 16.0,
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
                  color: const Color(0xFFEEE4EF)
                      .withValues(alpha: 0.12 * strength),
                  borderRadius: radius,
                  border: Border.all(
                    color: const Color(0xFFEEE4EF)
                        .withValues(alpha: 0.51 * strength),
                  ),
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildReplyExcerpt(Color foreground) {
    final onTap = widget.onJumpToReplySource;
    final fill = foreground == LunaColors.pureWhite
        ? LunaColors.pureBlack
        : LunaColors.pureWhite;
    final excerpt = DecoratedBox(
      decoration: BoxDecoration(
        color: fill.withAlpha(0x24),
        border: Border.all(color: foreground.withAlpha(0x28), width: 0.55),
        borderRadius: BorderRadius.circular(10),
      ),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 5),
        child: LunaReplyExcerpt(source: widget.replySource, color: foreground),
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
    final bool isSelecting = widget.isSelecting;
    final bool canSelect = !isSelecting && widget.onLongPressSelect != null;
    final double maxWidth = MediaQuery.sizeOf(context).width * 0.78;
    final Key bubbleKey = message.isUser
        ? LunaChatFeed.userBubbleKey(message.id)
        : LunaChatFeed.aiBubbleKey(message.id);

    final AppearanceConfigDto appearance =
        LunaRustBridge.appearanceConfig.value;
    final Color bubbleColor = message.isUser
        ? Color(appearance.userBubbleColor)
        : Color(appearance.aiBubbleColor);
    final foreground = LunaColors.onFill(bubbleColor);
    final textStyle = _bubbleTextStyle.copyWith(color: foreground);
    final borderColor = LunaColors.bubbleBorder(
      bubbleColor,
      isUser: message.isUser,
    );
    final double borderWidth = message.isUser ? 0.5 : 0.6;
    if (message.isRecalled) {
      return _buildRecalledBubble(maxWidth, bubbleColor, borderColor);
    }

    Widget buildBubbleCapsule({Key? key}) {
      final Widget? textChild;
      if (isSelecting) {
        textChild = _AiInlineSelectableText(
          key: ValueKey<String>(
            'sel_${message.id}_${widget.selectionSessionId}',
          ),
          text: message.text,
          style: textStyle,
          initialSelection: widget.initialSelection,
          lockedWidth: widget.lockedTextWidth,
          maxWidth: math.max(40.0, maxWidth - 32.0),
          onDismiss: widget.onDismissSelection,
          onReply: widget.onReply,
        );
      } else if (message.hasText) {
        textChild = Text(
          message.text,
          key: canSelect ? _textKey : null,
          textWidthBasis: TextWidthBasis.longestLine,
          style: textStyle,
        );
      } else {
        textChild = null;
      }
      final quote = message.replyToMessageId == null
          ? null
          : _buildReplyExcerpt(foreground);

      final Widget capsule = _GroupTransition<BorderRadius>(
        value: widget.borderRadius,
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
          border: Border.all(color: borderColor, width: borderWidth),
          radius: radius,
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
    if (message.hasPhotos) {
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
          _PhotoBubbleGroup(
            photos: message.photos,
            messageId: message.id,
            maxWidth: maxWidth,
            alignRight: message.isUser,
            onReply: widget.onReply,
          ),
          if (message.hasText) ...<Widget>[
            const SizedBox(height: 8.0),
            buildBubbleCapsule(),
          ],
        ],
      );
    } else {
      content = buildBubbleCapsule(key: bubbleKey);
    }

    content = _withReplyHighlight(widget.borderRadius, content);
    if (message.hasReaction) {
      content = Stack(
        clipBehavior: Clip.none,
        children: <Widget>[
          content,
          Positioned(
            right: message.isUser ? 6.0 : null,
            left: message.isUser ? null : 6.0,
            bottom: -13.0,
            child: _AnimatedReactionBadge(
              key: LunaChatFeed.reactionBadgeKey(message.id),
              emoji: message.reactionEmoji!,
              animate: widget.animateReaction,
            ),
          ),
        ],
      );
    }

    final onReply = widget.onReply;
    final bubble = onReply == null || isSelecting
        ? content
        : _SwipeToReply(
            fromRight: message.isUser,
            onReply: onReply,
            child: content,
          );
    final onRetry = widget.onRetry;
    return Align(
      alignment: message.isUser ? Alignment.centerRight : Alignment.centerLeft,
      child: onRetry == null
          ? bubble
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
                      color:
                          LunaBackdropStyle.glassToneOf(context) ==
                              LunaGlassTone.light
                          ? const Color(0xFFAA3549)
                          : Theme.of(context).colorScheme.error,
                      icon: const Icon(Icons.error_outline_rounded),
                    ),
                  ),
                ),
                Flexible(child: bubble),
              ],
            ),
    );
  }
}

/// Cute, ultra-minimalist native Android emoji reaction pill with elastic
/// jelly-pop settle and a delicate 6-point minimalist sparkle burst (0% idle).
class _AnimatedReactionBadge extends StatefulWidget {
  const _AnimatedReactionBadge({
    super.key,
    required this.emoji,
    this.animate = true,
  });

  final String emoji;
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
    if (widget.animate) _playEntrance(from: 0.0);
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
      _playEntrance(from: 0.35);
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
    final child = Container(
      padding: const EdgeInsets.symmetric(horizontal: 7.5, vertical: 3.5),
      decoration: BoxDecoration(
        color: const Color(0xFF17171A),
        borderRadius: BorderRadius.circular(14.0),
        border: Border.all(color: const Color(0x2AFFFFFF), width: 0.85),
        boxShadow: const <BoxShadow>[
          BoxShadow(
            color: Color(0xD8000000),
            blurRadius: 7.0,
            spreadRadius: 1.4,
            offset: Offset(0.0, 1.5),
          ),
        ],
      ),
      child: Text(
        widget.emoji,
        textAlign: TextAlign.center,
        style: const TextStyle(fontSize: 15.0, height: 1.05),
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
                  accentColor: Color(
                    LunaRustBridge.appearanceConfig.value.accentColor,
                  ),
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

/// Inline interactive text selection active only on the single long-pressed AI
/// bubble: renders zero-shift selection highlights underneath the exact `Text`,
/// plus smooth draggable teardrop range handles and a widened OLED Liquid Glass
/// `复制 | 全选` capsule in an Overlay with zero toast clutter.
class _AiInlineSelectableText extends StatefulWidget {
  const _AiInlineSelectableText({
    super.key,
    required this.text,
    required this.style,
    required this.initialSelection,
    required this.maxWidth,
    this.lockedWidth,
    this.onDismiss,
    this.onReply,
  });

  final String text;
  final TextStyle style;
  final TextSelection initialSelection;
  final double maxWidth;
  final double? lockedWidth;
  final VoidCallback? onDismiss;
  final VoidCallback? onReply;

  @override
  State<_AiInlineSelectableText> createState() =>
      _AiInlineSelectableTextState();
}

class _AiInlineSelectableTextState extends State<_AiInlineSelectableText> {
  final GlobalKey _textKey = GlobalKey();
  late int _start;
  late int _end;
  OverlayEntry? _overlayEntry;
  bool _dismissed = false;
  bool _hasBloomed = false;

  // Cached local selection highlight rectangles for instant repaint.
  List<Rect> _highlightRects = const <Rect>[];
  Offset? _startHandleGlobal;
  Offset? _endHandleGlobal;
  Offset? _capsuleAnchorGlobal;

  @override
  void initState() {
    super.initState();
    final int len = widget.text.length;
    if (len == 0) {
      _start = 0;
      _end = 0;
    } else if (widget.initialSelection.isValid &&
        !widget.initialSelection.isCollapsed) {
      _start = widget.initialSelection.start.clamp(0, len - 1);
      _end = widget.initialSelection.end.clamp(_start + 1, len);
    } else {
      _start = 0;
      _end = len;
    }

    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || _dismissed) return;
      _recomputeSelectionGeometry();
      _ensureOverlay();
    });
  }

  RenderParagraph? get _textParagraph {
    final RenderObject? renderObject = _textKey.currentContext
        ?.findRenderObject();
    return renderObject is RenderParagraph &&
            renderObject.hasSize &&
            renderObject.size.width > 0.5
        ? renderObject
        : null;
  }

  void _recomputeSelectionGeometry() {
    final RenderParagraph? box = _textParagraph;
    if (box == null) return;

    final TextSelection sel = TextSelection(
      baseOffset: _start,
      extentOffset: _end,
    );
    final List<ui.TextBox> boxes = box.getBoxesForSelection(sel);
    final List<Rect> rects = boxes
        .map((ui.TextBox b) => b.toRect())
        .toList(growable: false);

    Offset? startGlobal;
    Offset? endGlobal;
    Offset? anchorGlobal;
    if (boxes.isNotEmpty) {
      final ui.TextBox first = boxes.first;
      final ui.TextBox last = boxes.last;
      startGlobal = box.localToGlobal(Offset(first.left, first.bottom));
      endGlobal = box.localToGlobal(Offset(last.right, last.bottom));

      double minLeft = first.left;
      double maxRight = first.right;
      final double topY = first.top;
      for (final ui.TextBox b in boxes) {
        if ((b.top - topY).abs() <= 4.0) {
          minLeft = math.min(minLeft, b.left);
          maxRight = math.max(maxRight, b.right);
        }
      }
      anchorGlobal = box.localToGlobal(
        Offset((minLeft + maxRight) * 0.5, topY),
      );
    } else {
      anchorGlobal = box.localToGlobal(Offset(box.size.width * 0.5, 0.0));
    }

    if (mounted) {
      setState(() {
        _highlightRects = rects;
        _startHandleGlobal = startGlobal;
        _endHandleGlobal = endGlobal;
        _capsuleAnchorGlobal = anchorGlobal;
      });
    } else {
      _highlightRects = rects;
      _startHandleGlobal = startGlobal;
      _endHandleGlobal = endGlobal;
      _capsuleAnchorGlobal = anchorGlobal;
    }
    _overlayEntry?.markNeedsBuild();
  }

  void _ensureOverlay() {
    if (_dismissed || !mounted) return;
    final OverlayState? overlay = Overlay.maybeOf(context);
    if (overlay == null) return;
    if (_overlayEntry != null) {
      _overlayEntry!.markNeedsBuild();
      return;
    }

    _overlayEntry = OverlayEntry(
      builder: (BuildContext ctx) {
        final Offset? anchor = _capsuleAnchorGlobal;
        final Offset? startPos = _startHandleGlobal;
        final Offset? endPos = _endHandleGlobal;
        final Color accent = Color(
          LunaRustBridge.appearanceConfig.value.accentColor,
        );
        final bool shouldBloom = !_hasBloomed;
        _hasBloomed = true;

        return Stack(
          children: <Widget>[
            Positioned.fill(
              child: GestureDetector(
                behavior: HitTestBehavior.translucent,
                onTap: _dismiss,
              ),
            ),
            if (startPos != null)
              _LiquidSelectionHandle(
                key: LunaChatFeed.selectionStartHandleKey,
                anchor: startPos,
                isStart: true,
                accentColor: accent,
                onDragUpdate: (Offset globalPos) =>
                    _handleDrag(isStart: true, globalPos: globalPos),
              ),
            if (endPos != null)
              _LiquidSelectionHandle(
                key: LunaChatFeed.selectionEndHandleKey,
                anchor: endPos,
                isStart: false,
                accentColor: accent,
                onDragUpdate: (Offset globalPos) =>
                    _handleDrag(isStart: false, globalPos: globalPos),
              ),
            if (anchor != null)
              LunaActionCapsule(
                anchor: anchor,
                animateBloom: shouldBloom,
                actions: [
                  (
                    label: '复制',
                    key: LunaChatFeed.copyCapsuleKey,
                    onTap: _copySelected,
                  ),
                  (
                    label: '全选',
                    key: LunaChatFeed.selectAllCapsuleKey,
                    onTap: _selectAll,
                  ),
                  if (widget.onReply case final reply?)
                    (
                      label: '引用',
                      key: LunaChatFeed.replyCapsuleKey,
                      onTap: () {
                        _dismiss();
                        reply();
                      },
                    ),
                ],
              ),
          ],
        );
      },
    );
    overlay.insert(_overlayEntry!);
  }

  void _handleDrag({required bool isStart, required Offset globalPos}) {
    if (_dismissed || !mounted || widget.text.isEmpty) return;
    final RenderParagraph? box = _textParagraph;
    if (box == null) return;

    // Offset slightly upward from the teardrop bulb center straight into the
    // middle of the target text line for magnetic finger tracking.
    final Offset local = box.globalToLocal(globalPos) - const Offset(0.0, 14.0);
    final Offset clampedLocal = Offset(
      local.dx.clamp(0.0, box.size.width),
      local.dy.clamp(0.0, math.max(0.0, box.size.height - 1.0)),
    );
    final int offset = box
        .getPositionForOffset(clampedLocal)
        .offset
        .clamp(0, widget.text.length);

    int nextStart = _start;
    int nextEnd = _end;
    if (isStart) {
      if (offset < nextEnd) {
        nextStart = offset;
      } else if (offset > nextEnd) {
        nextStart = nextEnd;
        nextEnd = offset;
      } else {
        nextStart = math.max(0, nextEnd - 1);
      }
    } else {
      if (offset > nextStart) {
        nextEnd = offset;
      } else if (offset < nextStart) {
        nextEnd = nextStart;
        nextStart = offset;
      } else {
        nextEnd = math.min(widget.text.length, nextStart + 1);
      }
    }

    if (nextStart == nextEnd) {
      if (nextEnd < widget.text.length) {
        nextEnd = nextStart + 1;
      } else if (nextStart > 0) {
        nextStart = nextEnd - 1;
      }
    }

    if (nextStart != _start || nextEnd != _end) {
      _start = nextStart;
      _end = nextEnd;
      HapticFeedback.selectionClick();
      _recomputeSelectionGeometry();
    }
  }

  void _selectAll() {
    if (_dismissed || widget.text.isEmpty) return;
    if (_start != 0 || _end != widget.text.length) {
      _start = 0;
      _end = widget.text.length;
      HapticFeedback.selectionClick();
      _recomputeSelectionGeometry();
    } else {
      HapticFeedback.selectionClick();
    }
  }

  void _removeOverlay() {
    _overlayEntry?.remove();
    _overlayEntry = null;
  }

  void _dismiss() {
    if (_dismissed) return;
    _dismissed = true;
    _removeOverlay();
    widget.onDismiss?.call();
  }

  Future<void> _copySelected() async {
    final String raw = widget.text;
    final String picked = (raw.isNotEmpty && _start < _end)
        ? raw.substring(_start.clamp(0, raw.length), _end.clamp(0, raw.length))
        : raw;
    await Clipboard.setData(ClipboardData(text: picked));
    HapticFeedback.lightImpact();
    _dismiss();
  }

  @override
  void dispose() {
    _removeOverlay();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final Color accent = Color(
      LunaRustBridge.appearanceConfig.value.accentColor,
    );
    return CustomPaint(
      painter: _SelectionHighlightPainter(
        rects: _highlightRects,
        color: accent.withValues(alpha: 0.34),
      ),
      child: Text(
        widget.text,
        key: _textKey,
        textWidthBasis: TextWidthBasis.longestLine,
        style: widget.style,
      ),
    );
  }
}

class _SelectionHighlightPainter extends CustomPainter {
  const _SelectionHighlightPainter({required this.rects, required this.color});

  final List<Rect> rects;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    if (rects.isEmpty) return;
    final Paint paint = Paint()
      ..color = color
      ..isAntiAlias = true;
    for (final Rect r in rects) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(r.inflate(1.2), const Radius.circular(4.0)),
        paint,
      );
    }
  }

  @override
  bool shouldRepaint(covariant _SelectionHighlightPainter oldDelegate) =>
      oldDelegate.color != color || !listEquals(oldDelegate.rects, rects);
}

/// Smooth draggable teardrop range handle anchored at the start or end of
/// the active AI bubble selection.
class _LiquidSelectionHandle extends StatelessWidget {
  const _LiquidSelectionHandle({
    super.key,
    required this.anchor,
    required this.isStart,
    required this.accentColor,
    required this.onDragUpdate,
  });

  final Offset anchor;
  final bool isStart;
  final Color accentColor;
  final ValueChanged<Offset> onDragUpdate;

  static const double _hitSize = 44.0;

  @override
  Widget build(BuildContext context) {
    // Tip sits right at `anchor`; teardrop bulb hangs cleanly below-left (start)
    // or below-right (end) with generous 44x44dp touch area for effortless drag.
    final double left = isStart
        ? anchor.dx - _hitSize * 0.62
        : anchor.dx - _hitSize * 0.38;
    final double top = anchor.dy - 6.0;

    return Positioned(
      left: left,
      top: top,
      width: _hitSize,
      height: _hitSize,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onPanStart: (DragStartDetails d) => onDragUpdate(d.globalPosition),
        onPanUpdate: (DragUpdateDetails d) => onDragUpdate(d.globalPosition),
        child: CustomPaint(
          painter: _TeardropHandlePainter(isStart: isStart, color: accentColor),
        ),
      ),
    );
  }
}

class _TeardropHandlePainter extends CustomPainter {
  const _TeardropHandlePainter({required this.isStart, required this.color});

  final bool isStart;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double r = 8.2;
    final Offset center = Offset(
      isStart ? size.width * 0.44 : size.width * 0.56,
      15.5,
    );

    // Classic pointed teardrop pointing toward the exact selection boundary.
    final Path path = Path();
    if (isStart) {
      final Offset tip = Offset(center.dx + r * 0.92, center.dy - r * 0.92);
      path
        ..addOval(Rect.fromCircle(center: center, radius: r))
        ..moveTo(center.dx, center.dy - r)
        ..lineTo(tip.dx, tip.dy)
        ..lineTo(center.dx + r, center.dy)
        ..close();
    } else {
      final Offset tip = Offset(center.dx - r * 0.92, center.dy - r * 0.92);
      path
        ..addOval(Rect.fromCircle(center: center, radius: r))
        ..moveTo(center.dx, center.dy - r)
        ..lineTo(tip.dx, tip.dy)
        ..lineTo(center.dx - r, center.dy)
        ..close();
    }

    canvas.drawShadow(path, const Color(0xCC000000), 4.0, true);
    canvas.drawPath(
      path,
      Paint()
        ..color = color
        ..isAntiAlias = true,
    );
    // Subtle crisp glass rim highlight so the handle pops cleanly on OLED dark.
    canvas.drawCircle(
      Offset(center.dx - 1.8, center.dy - 1.6),
      2.3,
      Paint()
        ..color = const Color(0x55FFFFFF)
        ..isAntiAlias = true,
    );
  }

  @override
  bool shouldRepaint(covariant _TeardropHandlePainter oldDelegate) =>
      oldDelegate.color != color || oldDelegate.isStart != isStart;
}

class _PhotoBubbleGroup extends StatelessWidget {
  const _PhotoBubbleGroup({
    required this.photos,
    required this.messageId,
    required this.maxWidth,
    required this.alignRight,
    this.onReply,
  });

  final List<LunaPickedPhoto> photos;
  final String messageId;
  final double maxWidth;
  final bool alignRight;
  final VoidCallback? onReply;

  @override
  Widget build(BuildContext context) {
    if (photos.length == 1) {
      return _PhotoPreviewBubble(
        photo: photos.first,
        heroTag: alignRight ? null : (messageId, 0),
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
              heroTag: alignRight ? null : (messageId, index),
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
    required this.width,
    required this.height,
    this.onReply,
  });

  final LunaPickedPhoto photo;
  final Object? heroTag;
  final double width;
  final double height;
  final VoidCallback? onReply;

  static Widget _fallback() => const ColoredBox(
    color: Color(0xFF141416),
    child: Center(child: LunaGlyph.photo(size: 28.0)),
  );

  @override
  Widget build(BuildContext context) {
    final bool isGif =
        photo.path.toLowerCase().endsWith('.gif') ||
        photo.name.toLowerCase().endsWith('.gif');
    final preview = Container(
      width: width,
      height: height,
      decoration: BoxDecoration(
        color: const Color(0xFF141416),
        borderRadius: BorderRadius.circular(18.0),
        border: Border.all(color: LunaColors.userBubbleBorder, width: 0.5),
      ),
      child: ClipRRect(
        borderRadius: BorderRadius.circular(17.5),
        child: photo.path.isEmpty
            ? _fallback()
            : isGif
            ? Image(
                image: LunaOriginalFileImage(File(photo.path)),
                fit: BoxFit.cover,
                gaplessPlayback: true,
                errorBuilder: (_, _, _) => _fallback(),
              )
            : LunaCoverFileImage(
                path: photo.path,
                errorBuilder: (_, _, _) => _fallback(),
              ),
      ),
    );
    final tag = heroTag;
    if (tag == null || photo.path.isEmpty) {
      return onReply == null
          ? preview
          : LunaPhotoActions(
              path: photo.path,
              onReply: onReply,
              child: preview,
            );
    }
    void open() {
      LunaDiagnostics.record(LunaEvent.mediaOpened);
      showLunaPhotoViewer(context, photo.path, tag);
    }

    return Semantics(
      button: true,
      label: '放大 AI 图片',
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
