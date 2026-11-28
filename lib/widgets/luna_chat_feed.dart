import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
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
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_icons.dart';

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
///   cocoa-rosewood (`#381D1A`) Luna AI capsules (left), zero muddy shadow
///   halos, zero avatars, and zero timestamps.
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
  });

  final String? conversationId;
  final List<LunaChatMessage> messages;
  final ValueListenable<double>? inputBarHeightListenable;
  final bool suppressNextEntranceAnimation;

  /// The bubble that initiated a new conversation from the blank feed.
  final String? conversationEntryMessageId;

  static const Key feedListKey = Key('luna_chat_feed');
  static const Key copyCapsuleKey = Key('luna_ai_copy_capsule');
  static const Key selectAllCapsuleKey = Key('luna_ai_select_all_capsule');
  static const Key selectionStartHandleKey = Key('luna_ai_sel_start_handle');
  static const Key selectionEndHandleKey = Key('luna_ai_sel_end_handle');

  static Key userBubbleKey(String messageId) => Key('luna_msg_user_$messageId');
  static Key aiBubbleKey(String messageId) => Key('luna_msg_ai_$messageId');
  static Key reactionBadgeKey(String messageId) =>
      Key('luna_msg_reaction_$messageId');

  @override
  State<LunaChatFeed> createState() => _LunaChatFeedState();
}

class _LunaChatFeedState extends State<LunaChatFeed>
    with SingleTickerProviderStateMixin {
  static const double _defaultInputBarHeight = 56.0;
  static const double _bottomFeedClearance = 34.0;
  static const double _topControlsClearance = 104.0;
  static const int _rampSamples = 8;
  static const double _composerEdgeLeadDp = 36.0;

  final ScrollController _scrollController = ScrollController();
  final Set<String> _freshMessageIds = <String>{};
  final Set<String> _freshReactionIds = <String>{};
  late final AnimationController _switchController;
  late final CurvedAnimation _switchOpacity;

  ui.FragmentProgram? _softEdgeProgram;
  ui.FragmentShader? _softEdgeHShader;
  ui.FragmentShader? _softEdgeVShader;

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
    _softEdgeHShader?.dispose();
    _softEdgeVShader?.dispose();
    _softEdgeHShader = program.fragmentShader();
    _softEdgeVShader = program.fragmentShader();
  }

  @override
  void didUpdateWidget(covariant LunaChatFeed oldWidget) {
    super.didUpdateWidget(oldWidget);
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
    final bool silentHydration = widget.suppressNextEntranceAnimation;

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
      _selectingMessageId = null;
      _pendingScrollReset = true;
      _pendingScrollToBottom = false;
      _pendingInstantKeyboardFollow = false;
      _followExpandingFeed = false;
      if (switchedConversation) {
        _switchController.forward(from: 0.0);
      }
    } else if (_freshMessageIds.isNotEmpty) {
      _pendingScrollToBottom = true;
      _pendingInstantKeyboardFollow = false;
      _followExpandingFeed = true;
    }

    if (_pendingScrollReset || _pendingScrollToBottom) {
      _scheduleScrollAdjustment();
    }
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
      if (message.hasReaction &&
          before?.reactionEmoji != message.reactionEmoji) {
        _freshReactionIds.add(message.id);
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

  @override
  void dispose() {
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
    final EdgeInsets safePadding = MediaQuery.paddingOf(context);
    final double keyboardInset = MediaQuery.viewInsetsOf(context).bottom;

    if (keyboardInset > _lastKeyboardInset + 1.0) {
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

    final double topPadding = safePadding.top + _topControlsClearance;
    final double barBottomSpacing = math.max(
      safePadding.bottom + 20.0,
      keyboardInset + 12.0,
    );

    final ValueListenable<double>? heightListenable =
        widget.inputBarHeightListenable;

    if (heightListenable == null) {
      return _buildStage(
        safeTop: safePadding.top,
        topPadding: topPadding,
        barBottomSpacing: barBottomSpacing,
        visibleBarHeight: _defaultInputBarHeight,
      );
    }

    return ValueListenableBuilder<double>(
      valueListenable: heightListenable,
      builder: (BuildContext context, double visibleBarHeight, Widget? _) {
        if (visibleBarHeight > _lastVisibleBarHeight + 1.0 &&
            widget.messages.isNotEmpty) {
          _pendingScrollToBottom = true;
          _followExpandingFeed = true;
          _scheduleScrollAdjustment();
        }
        _lastVisibleBarHeight = visibleBarHeight;
        return _buildStage(
          safeTop: safePadding.top,
          topPadding: topPadding,
          barBottomSpacing: barBottomSpacing,
          visibleBarHeight: visibleBarHeight,
        );
      },
    );
  }

  Widget _buildStage({
    required double safeTop,
    required double topPadding,
    required double barBottomSpacing,
    required double visibleBarHeight,
  }) {
    final List<LunaChatMessage> messages = widget.messages;
    final int count = messages.length;
    final double bottomPadding =
        barBottomSpacing + visibleBarHeight + _bottomFeedClearance;

    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints constraints) {
        final double viewportHeight = constraints.maxHeight;
        final double barTop =
            (viewportHeight - barBottomSpacing - visibleBarHeight).clamp(
              0.0,
              viewportHeight,
            );

        final Widget listView = Listener(
          behavior: HitTestBehavior.translucent,
          onPointerDown: (_) {
            // Tapping outside an active selection is handled by FocusNode /
            // backdrop tap; keeping Listener passive avoids fighting handles.
          },
          child: NotificationListener<Notification>(
            onNotification: _handleScrollNotification,
            child: ListView.builder(
              key: LunaChatFeed.feedListKey,
              controller: _scrollController,
              reverse: false,
              keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
              physics: count == 0
                  ? const NeverScrollableScrollPhysics()
                  : const BouncingScrollPhysics(
                      parent: AlwaysScrollableScrollPhysics(),
                    ),
              padding: EdgeInsets.fromLTRB(
                16.0,
                topPadding,
                16.0,
                bottomPadding,
              ),
              itemCount: count,
              itemBuilder: (BuildContext context, int index) {
                final LunaChatMessage message = messages[index];
                final LunaChatMessage? previous = index > 0
                    ? messages[index - 1]
                    : null;
                final double topSpacing = previous == null
                    ? 0.0
                    : (previous.sender == message.sender ? 8.0 : 14.0);
                final double bottomSpacing = message.hasReaction ? 12.0 : 0.0;
                final bool animateEntrance = _freshMessageIds.contains(
                  message.id,
                );
                final bool animateReaction =
                    message.hasReaction &&
                    _freshReactionIds.contains(message.id);
                final bool isSelecting =
                    !message.isUser && _selectingMessageId == message.id;

                return _AnimatedMessageBubble(
                  key: ValueKey<String>(message.id),
                  index: index,
                  isUser: message.isUser,
                  animateEntrance: animateEntrance,
                  child: Padding(
                    padding: EdgeInsets.only(
                      top: topSpacing,
                      bottom: bottomSpacing,
                    ),
                    child: _LunaMessageBubble(
                      message: message,
                      animateReaction: animateReaction,
                      isSelecting: isSelecting,
                      selectionSessionId: _selectionSessionId,
                      initialSelection: isSelecting
                          ? _initialSelection
                          : const TextSelection.collapsed(offset: 0),
                      lockedTextWidth: isSelecting ? _selectingTextWidth : null,
                      onLongPressSelect: !message.isUser && message.hasText
                          ? (TextSelection sel, double measuredWidth) =>
                                _beginAiBubbleSelection(
                                  messageId: message.id,
                                  selection: sel,
                                  textWidth: measuredWidth,
                                )
                          : null,
                      onDismissSelection: _dismissAiBubbleSelection,
                    ),
                  ),
                );
              },
            ),
          ),
        );

        // Pure compositor opacity dissolve (0% GPU cost at opacity 1.0, zero
        // RenderObject swap, zero independent translation/scale competing with
        // the sidebar's main-stage parallax).
        final Widget transitionedListView = FadeTransition(
          opacity: _switchOpacity,
          child: listView,
        );

        if (count == 0) {
          return transitionedListView;
        }

        final AppearanceConfigDto appearance =
            LunaRustBridge.appearanceConfig.value;
        final bool hasCustomChatWallpaper =
            appearance.chatBgImagePath.isNotEmpty &&
            File(appearance.chatBgImagePath).existsSync();
        final Color feedCanvasColor = Color(appearance.chatBgColor);

        final ui.FragmentShader? hShader = _softEdgeHShader;
        final ui.FragmentShader? vShader = _softEdgeVShader;
        if (!hasCustomChatWallpaper &&
            hShader != null &&
            vShader != null &&
            ui.ImageFilter.isShaderFilterSupported &&
            viewportHeight > 1.0) {
          final double barBottom = (barTop + visibleBarHeight).clamp(
            barTop + 1.0,
            viewportHeight,
          );
          final double topCrispY = (safeTop + 100.0).clamp(
            safeTop + 12.0,
            viewportHeight * 0.45,
          );
          final double botCrispY = (barTop - _composerEdgeLeadDp).clamp(
            topCrispY + 1.0,
            viewportHeight - 1.0,
          );
          // Preserve the previous curve beneath the glass, using the same
          // geometry bounds as the original feed.
          final double legacyBotCrispY = (barTop - 52.0).clamp(
            topCrispY + 1.0,
            viewportHeight - 1.0,
          );
          final double invH = 1.0 / viewportHeight;

          void configurePass(
            ui.FragmentShader shader, {
            required double axisX,
            required double axisY,
            required double applyAtten,
          }) {
            shader
              ..setFloat(0, 0.0) // engine-populated uSize.x
              ..setFloat(1, 0.0) // engine-populated uSize.y
              ..setFloat(2, viewportHeight)
              ..setFloat(3, safeTop * invH)
              ..setFloat(4, topCrispY * invH)
              ..setFloat(5, botCrispY * invH)
              ..setFloat(6, barTop * invH)
              ..setFloat(7, barBottom * invH)
              ..setFloat(8, axisX)
              ..setFloat(9, axisY)
              ..setFloat(10, applyAtten)
              ..setFloat(11, legacyBotCrispY * invH);
          }

          configurePass(hShader, axisX: 1.0, axisY: 0.0, applyAtten: 0.0);
          configurePass(vShader, axisX: 0.0, axisY: 1.0, applyAtten: 1.0);

          // Keep the original kernel at the top and beneath the glass;
          // only the narrow light transition above the bar uses 9 taps.
          return ImageFiltered(
            imageFilter: ui.ImageFilter.shader(vShader),
            child: ImageFiltered(
              imageFilter: ui.ImageFilter.shader(hShader),
              child: ColoredBox(
                color: feedCanvasColor,
                child: transitionedListView,
              ),
            ),
          );
        }

        return ShaderMask(
          blendMode: BlendMode.dstIn,
          shaderCallback: (Rect bounds) => _buildEdgeDissolveShader(
            bounds: bounds,
            safeTop: safeTop,
            barTop: barTop,
          ),
          child: transitionedListView,
        );
      },
    );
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
    if (h <= 1.0) {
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
  bool _isAnimating = false;

  @override
  void initState() {
    super.initState();
    if (widget.animateEntrance) {
      _isAnimating = true;
      if (widget.isUser) {
        _controller = AnimationController.unbounded(vsync: this, value: 0.0)
          ..animateWith(
            SpringSimulation(
              _userLaunchSpring,
              0.0,
              1.0,
              1.4,
              tolerance: _userSpringTolerance,
            ),
          ).whenComplete(() {
            if (mounted) {
              setState(() => _isAnimating = false);
            }
          });
      } else {
        _controller = AnimationController(vsync: this, duration: _aiDuration)
          ..addStatusListener(_handleStatus)
          ..forward();
      }
    }
  }

  void _handleStatus(AnimationStatus status) {
    if (status == AnimationStatus.completed && mounted) {
      setState(() => _isAnimating = false);
    }
  }

  @override
  void dispose() {
    _controller
      ?..removeStatusListener(_handleStatus)
      ..dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    // ListView.builder supplies one repaint boundary per row.
    final AnimationController? controller = _controller;
    if (!_isAnimating || controller == null) {
      return widget.child;
    }

    return AnimatedBuilder(
      animation: controller,
      child: widget.child,
      builder: (BuildContext context, Widget? child) {
        if (widget.isUser) {
          final double rawT = controller.value.clamp(0.0, 1.08);
          final double opacity = (rawT / 0.25).clamp(0.0, 1.0);
          final double launchOffsetY = widget.index < 3 ? 140.0 : 72.0;
          final double dx = 14.0 * (1.0 - rawT);
          final double dy = launchOffsetY * (1.0 - rawT);
          final double scaleX = 0.76 + 0.24 * rawT;
          final double scaleY = 0.66 + 0.34 * rawT;

          return Opacity(
            opacity: opacity,
            child: Transform.translate(
              offset: Offset(dx, dy),
              child: Transform(
                alignment: Alignment.bottomRight,
                transform: Matrix4.diagonal3Values(scaleX, scaleY, 1.0),
                child: child,
              ),
            ),
          );
        }

        // Calm, crisp WeChat-style bottom-left pop-in for Luna AI replies.
        final double t = controller.value.clamp(0.0, 1.0);
        final double eased = Curves.easeOutQuart.transform(t);
        final double opacity = (t / 0.55).clamp(0.0, 1.0);
        final double dx = -18.0 * (1.0 - eased);
        final double dy = 10.0 * (1.0 - eased);
        final double scale = 0.90 + 0.10 * eased;

        return Opacity(
          opacity: opacity,
          child: Transform.translate(
            offset: Offset(dx, dy),
            child: Transform.scale(
              scale: scale,
              alignment: Alignment.bottomLeft,
              child: child,
            ),
          ),
        );
      },
    );
  }
}

class _LunaMessageBubble extends StatefulWidget {
  const _LunaMessageBubble({
    required this.message,
    this.animateReaction = false,
    this.isSelecting = false,
    this.selectionSessionId = 0,
    this.initialSelection = const TextSelection.collapsed(offset: 0),
    this.lockedTextWidth,
    this.onLongPressSelect,
    this.onDismissSelection,
  });

  final LunaChatMessage message;
  final bool animateReaction;
  final bool isSelecting;
  final int selectionSessionId;
  final TextSelection initialSelection;
  final double? lockedTextWidth;
  final void Function(TextSelection selection, double measuredWidth)?
  onLongPressSelect;
  final VoidCallback? onDismissSelection;

  @override
  State<_LunaMessageBubble> createState() => _LunaMessageBubbleState();
}

class _LunaMessageBubbleState extends State<_LunaMessageBubble> {
  late final GlobalKey _textKey = GlobalKey();

  static const TextStyle _bubbleTextStyle = TextStyle(
    color: LunaColors.primaryText,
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
    final Color borderColor = message.isUser
        ? LunaColors.userBubbleBorder
        : LunaColors.aiBubbleBorder;
    final double borderWidth = message.isUser ? 0.5 : 0.6;

    Widget buildBubbleCapsule({Key? key}) {
      final Widget textChild;
      if (isSelecting) {
        textChild = _AiInlineSelectableText(
          key: ValueKey<String>(
            'sel_${message.id}_${widget.selectionSessionId}',
          ),
          text: message.text,
          style: _bubbleTextStyle,
          initialSelection: widget.initialSelection,
          lockedWidth: widget.lockedTextWidth,
          maxWidth: math.max(40.0, maxWidth - 32.0),
          onDismiss: widget.onDismissSelection,
        );
      } else {
        textChild = Text(
          message.text,
          key: canSelect ? _textKey : null,
          textWidthBasis: TextWidthBasis.longestLine,
          style: _bubbleTextStyle,
        );
      }

      final Widget capsule = Container(
        key: key,
        constraints: BoxConstraints(maxWidth: maxWidth),
        padding: const EdgeInsets.symmetric(horizontal: 16.0, vertical: 11.0),
        decoration: BoxDecoration(
          color: bubbleColor,
          borderRadius: BorderRadius.circular(22.0),
          border: Border.all(color: borderColor, width: borderWidth),
        ),
        child: textChild,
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
          _PhotoBubbleGroup(
            photos: message.photos,
            maxWidth: maxWidth,
            alignRight: message.isUser,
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

    return Align(
      alignment: message.isUser ? Alignment.centerRight : Alignment.centerLeft,
      child: content,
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

  late final AnimationController _popController = AnimationController.unbounded(
    vsync: this,
    value: widget.animate ? 0.0 : 1.0,
  );
  late final AnimationController _sparkleController = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 580),
  );
  late final Listenable _merged = Listenable.merge(<Listenable>[
    _popController,
    _sparkleController,
  ]);

  @override
  void initState() {
    super.initState();
    if (widget.animate) {
      _playEntrance(from: 0.0);
    }
  }

  void _playEntrance({required double from}) {
    _popController.animateWith(SpringSimulation(_popSpring, from, 1.0, 2.5));
    _sparkleController.forward(from: 0.0);
  }

  @override
  void didUpdateWidget(covariant _AnimatedReactionBadge oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.emoji != widget.emoji) {
      _playEntrance(from: 0.35);
    }
  }

  @override
  void dispose() {
    _popController.dispose();
    _sparkleController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final Color accent = Color(
      LunaRustBridge.appearanceConfig.value.accentColor,
    );
    return AnimatedBuilder(
      animation: _merged,
      builder: (BuildContext context, Widget? child) {
        final double v = _popController.value.clamp(0.0, 1.32);
        final double opacity = (v / 0.38).clamp(0.0, 1.0);
        final double overshoot = (v - 1.0).clamp(-0.35, 0.32);
        // Cute chubby jelly squash-and-stretch during the spring settle.
        final double sx = (v + overshoot * 0.14).clamp(0.0, 1.38);
        final double sy = (v - overshoot * 0.10).clamp(0.0, 1.32);
        final double dy = -5.5 * (1.0 - v.clamp(0.0, 1.0));
        final double tilt =
            (1.0 - v.clamp(0.0, 1.0)) * -0.22 + overshoot * 0.18;
        final double sp = _sparkleController.value;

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
                      accentColor: accent,
                    ),
                  ),
                ),
              ),
            Opacity(
              opacity: opacity,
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
      },
      child: Container(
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
      ),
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
  });

  final String text;
  final TextStyle style;
  final TextSelection initialSelection;
  final double maxWidth;
  final double? lockedWidth;
  final VoidCallback? onDismiss;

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
              _LiquidCopySelectionCapsule(
                anchor: anchor,
                animateBloom: shouldBloom,
                onCopy: _copySelected,
                onSelectAll: _selectAll,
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

/// Fluid spring-morphing OLED Liquid Glass floating capsule (`复制 | 全选`)
/// anchored directly above the selected AI message range.
class _LiquidCopySelectionCapsule extends StatefulWidget {
  const _LiquidCopySelectionCapsule({
    required this.anchor,
    required this.onCopy,
    required this.onSelectAll,
    this.animateBloom = true,
  });

  final Offset anchor;
  final VoidCallback onCopy;
  final VoidCallback onSelectAll;
  final bool animateBloom;

  @override
  State<_LiquidCopySelectionCapsule> createState() =>
      _LiquidCopySelectionCapsuleState();
}

class _LiquidCopySelectionCapsuleState
    extends State<_LiquidCopySelectionCapsule>
    with SingleTickerProviderStateMixin {
  static const SpringDescription _bloomSpring = SpringDescription(
    mass: 1.0,
    stiffness: 340.0,
    damping: 20.5,
  );

  late final AnimationController _anim = AnimationController.unbounded(
    vsync: this,
    value: widget.animateBloom ? 0.0 : 1.0,
  );

  @override
  void initState() {
    super.initState();
    if (widget.animateBloom) {
      _anim.animateWith(SpringSimulation(_bloomSpring, 0.0, 1.0, 2.6));
    }
  }

  @override
  void dispose() {
    _anim.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final Size screen = MediaQuery.sizeOf(context);
    final EdgeInsets safe = MediaQuery.paddingOf(context);
    const double pillWidth = 118.0;
    const double pillHeight = 40.0;

    final double left = (widget.anchor.dx - pillWidth * 0.5).clamp(
      12.0,
      math.max(12.0, screen.width - pillWidth - 12.0),
    );
    // Snugly float 10dp directly above the exact selected text top edge.
    final double preferredTop = widget.anchor.dy - pillHeight - 10.0;
    final double top = preferredTop < safe.top + 12.0
        ? (widget.anchor.dy + 34.0).clamp(
            safe.top + 12.0,
            screen.height - safe.bottom - pillHeight - 16.0,
          )
        : preferredTop;

    const TextStyle actionStyle = TextStyle(
      color: LunaColors.pureWhite,
      fontSize: 14.0,
      fontWeight: FontWeight.w600,
      letterSpacing: 0.3,
      decoration: TextDecoration.none,
    );

    return Positioned(
      left: left,
      top: top,
      child: AnimatedBuilder(
        animation: _anim,
        builder: (BuildContext context, Widget? child) {
          final double raw = _anim.value;
          final double t = raw.clamp(0.0, 1.12);
          final double clamped = raw.clamp(0.0, 1.0);
          final double sx = ui.lerpDouble(0.68, 1.0, t)!;
          final double sy = ui.lerpDouble(0.42, 1.0, t)!;
          final double dy = 12.0 * (1.0 - clamped);
          final double opacity = ((clamped - 0.04) / 0.32).clamp(0.0, 1.0);
          return Opacity(
            opacity: opacity,
            child: Transform.translate(
              offset: Offset(0.0, dy),
              child: Transform(
                alignment: Alignment.bottomCenter,
                transform: Matrix4.diagonal3Values(
                  sx.clamp(0.5, 1.08),
                  sy.clamp(0.3, 1.08),
                  1.0,
                ),
                child: child,
              ),
            ),
          );
        },
        child: Material(
          type: MaterialType.transparency,
          child: LiquidGlassCard(
            borderRadius: 20.0,
            rimIntensity: 0.72,
            frostStrength: 0.38,
            rimAngleRad: -0.22,
            child: SizedBox(
              width: pillWidth,
              height: pillHeight,
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: GestureDetector(
                      key: LunaChatFeed.copyCapsuleKey,
                      behavior: HitTestBehavior.opaque,
                      onTap: widget.onCopy,
                      child: const Center(
                        child: Text('复制', style: actionStyle),
                      ),
                    ),
                  ),
                  Container(
                    width: 0.75,
                    height: 15.0,
                    color: const Color(0x22FFFFFF),
                  ),
                  Expanded(
                    child: GestureDetector(
                      key: LunaChatFeed.selectAllCapsuleKey,
                      behavior: HitTestBehavior.opaque,
                      onTap: widget.onSelectAll,
                      child: const Center(
                        child: Text('全选', style: actionStyle),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _PhotoBubbleGroup extends StatelessWidget {
  const _PhotoBubbleGroup({
    required this.photos,
    required this.maxWidth,
    required this.alignRight,
  });

  final List<LunaPickedPhoto> photos;
  final double maxWidth;
  final bool alignRight;

  @override
  Widget build(BuildContext context) {
    if (photos.length == 1) {
      return _PhotoPreviewBubble(
        photo: photos.first,
        width: math.min(220.0, maxWidth),
        height: 176.0,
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
          for (final LunaPickedPhoto photo in photos)
            _PhotoPreviewBubble(
              photo: photo,
              width: tileSize,
              height: tileSize,
            ),
        ],
      ),
    );
  }
}

class _PhotoPreviewBubble extends StatelessWidget {
  const _PhotoPreviewBubble({
    required this.photo,
    required this.width,
    required this.height,
  });

  final LunaPickedPhoto photo;
  final double width;
  final double height;

  static Widget _fallback() => const ColoredBox(
    color: Color(0xFF141416),
    child: Center(child: LunaPhotoGlyph(size: 28.0)),
  );

  @override
  Widget build(BuildContext context) {
    final bool isGif =
        photo.path.toLowerCase().endsWith('.gif') ||
        photo.name.toLowerCase().endsWith('.gif');
    return Container(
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
            ? Image.file(
                File(photo.path),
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
  }
}
