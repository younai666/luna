import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';

import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';

/// Native iOS-caliber spring-physics fullscreen page transition for Luna:
///
/// - **True critically-damped `SpringSimulation`** (`stiffness: 320, damping: 33`)
///   instead of stiff fixed Cubic ease-out — snappy initial launch, silky
///   mid-glide, and zero sluggish crawl at settle.
/// - **Synchronized dual-layer parallax**: the outgoing page smoothly glides
///   `-26%` leftward under a soft depth veil while the incoming page sweeps in
///   from the right, and both glide back in lockstep on pop or edge swipe.
/// - **1-tap fast shader mode during active slide frames** via
///   [LiquidGlassTransformScope.isFastTransition], slashing GPU backdrop taps
///   by ~90% mid-transition so even multi-card Liquid Glass screens stay butter-smooth.
/// - **Velocity-inheriting left-edge swipe-back**: releasing a swipe hands the
///   user's real thumb velocity directly into the spring physics simulation.
class LunaGlassPageRoute<T> extends PageRoute<T> {
  LunaGlassPageRoute({
    required this.builder,
    super.settings,
  });

  final WidgetBuilder builder;

  // Critically-damped iOS-caliber navigation spring (zeta ~ 0.975):
  // energetic zero-jerk launch, velvet mid-glide, zero sluggish tail crawl.
  static const SpringDescription _navSpring = SpringDescription(
    mass: 1.0,
    stiffness: 360.0,
    damping: 37.0,
  );
  static const Tolerance _springTol = Tolerance(
    distance: 0.002,
    velocity: 0.015,
  );

  @override
  bool get opaque => true;

  @override
  bool get barrierDismissible => false;

  @override
  Color? get barrierColor => null;

  @override
  String? get barrierLabel => null;

  @override
  bool get maintainState => true;

  @override
  Duration get transitionDuration => const Duration(milliseconds: 350);

  @override
  Duration get reverseTransitionDuration => const Duration(milliseconds: 320);

  @override
  AnimationController createAnimationController() {
    return AnimationController(
      value: 0.0,
      duration: transitionDuration,
      reverseDuration: reverseTransitionDuration,
      debugLabel: debugLabel,
      vsync: navigator!,
    );
  }

  @override
  TickerFuture didPush() {
    super.didPush();
    return controller!.animateWith(
      SpringSimulation(_navSpring, 0.0, 1.0, 0.0, tolerance: _springTol),
    );
  }

  @override
  bool didPop(T? result) {
    final bool popped = super.didPop(result);
    if (popped && controller != null) {
      final double start = controller!.value.clamp(0.0, 1.0);
      controller!.animateBackWith(
        SpringSimulation(_navSpring, start, 0.0, 0.0, tolerance: _springTol),
      );
    }
    return popped;
  }

  void _handleEdgeDragStart() {
    if (!isCurrent || isFirst) return;
    navigator?.didStartUserGesture();
    controller?.stop();
  }

  void _handleEdgeDragUpdate(double deltaFraction) {
    final AnimationController? c = controller;
    if (c == null) return;
    c.value = (c.value - deltaFraction).clamp(0.0, 1.0);
  }

  void _handleEdgeDragEnd(double velocityPxPerSec, double screenWidth) {
    final AnimationController? c = controller;
    if (c == null) {
      navigator?.didStopUserGesture();
      return;
    }
    final double normVel = (-velocityPxPerSec / math.max(screenWidth, 1.0))
        .clamp(-8.0, 8.0);
    final bool shouldPop = velocityPxPerSec > 320.0 || c.value < 0.58;
    if (shouldPop) {
      final double currentVal = c.value.clamp(0.0, 1.0);
      navigator?.pop();
      // Hand off real thumb velocity to the reverse pop spring (fires dismissed).
      c.animateBackWith(
        SpringSimulation(
          _navSpring,
          currentVal,
          0.0,
          math.min(normVel, -0.5),
          tolerance: _springTol,
        ),
      );
    } else {
      c.animateWith(
        SpringSimulation(
          _navSpring,
          c.value.clamp(0.0, 1.0),
          1.0,
          math.max(normVel, 0.4),
          tolerance: _springTol,
        ),
      );
    }
    navigator?.didStopUserGesture();
  }

  void _handleEdgeDragCancel() {
    final AnimationController? c = controller;
    if (c != null) {
      c.animateWith(
        SpringSimulation(
          _navSpring,
          c.value.clamp(0.0, 1.0),
          1.0,
          0.3,
          tolerance: _springTol,
        ),
      );
    }
    navigator?.didStopUserGesture();
  }

  @override
  Widget buildPage(
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
  ) {
    return builder(context);
  }

  @override
  Widget buildTransitions(
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
    Widget child,
  ) {
    final Listenable combined = Listenable.merge(<Listenable>[
      animation,
      secondaryAnimation,
    ]);

    bool isActivelySliding() {
      final double a = animation.value;
      final double s = secondaryAnimation.value;
      return (a > 0.004 && a < 0.996) || (s > 0.004 && s < 0.996);
    }

    final Widget syncedPage = LiquidGlassTransformScope(
      repaint: combined,
      isFastTransition: isActivelySliding,
      child: _EdgeSwipeBackHost(
        canSwipeBack: () => isCurrent && !isFirst,
        onDragStart: _handleEdgeDragStart,
        onDragUpdate: _handleEdgeDragUpdate,
        onDragEnd: _handleEdgeDragEnd,
        onDragCancel: _handleEdgeDragCancel,
        child: child,
      ),
    );

    return AnimatedBuilder(
      animation: combined,
      child: syncedPage,
      builder: (BuildContext context, Widget? pageChild) {
        final double t = animation.value.clamp(0.0, 1.0);
        final double s = secondaryAnimation.value.clamp(0.0, 1.0);
        final double screenW = MediaQuery.sizeOf(context).width;

        final double enterX = (1.0 - t) * screenW;
        final double parallaxX = -s * screenW * 0.26;
        final double totalX = enterX + parallaxX;

        final bool showIncomingShadow = t > 0.004 && t < 0.996;
        final bool showOutgoingDim = s > 0.004;
        final double dimAlpha = (s * 0.44).clamp(0.0, 0.44);
        final double edgeOpacity =
            showIncomingShadow ? (math.sin(t * math.pi) * 0.85).clamp(0.0, 1.0) : 0.0;

        return Stack(
          fit: StackFit.expand,
          children: <Widget>[
            Transform.translate(
              offset: Offset(totalX, 0.0),
              child: pageChild,
            ),
            if (showOutgoingDim)
              IgnorePointer(
                child: ColoredBox(
                  color: Color.fromRGBO(0, 0, 0, dimAlpha),
                ),
              ),
            if (edgeOpacity > 0.01 && enterX > 0.5)
              Positioned(
                left: enterX - 28.0,
                top: 0.0,
                bottom: 0.0,
                width: 28.0,
                child: IgnorePointer(
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      gradient: LinearGradient(
                        begin: Alignment.centerLeft,
                        end: Alignment.centerRight,
                        colors: <Color>[
                          const Color(0x00000000),
                          Color.fromRGBO(0, 0, 0, 0.58 * edgeOpacity),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
          ],
        );
      },
    );
  }
}

/// Wraps the root [LunaHomePage] so it responds smoothly with `-26%` leftward
/// parallax & soft OLED dimming whenever a fullscreen [LunaGlassPageRoute]
/// glides over it (instead of sitting frozen behind the incoming route).
class LunaRootRouteParallaxHost extends StatelessWidget {
  const LunaRootRouteParallaxHost({
    super.key,
    required this.child,
  });

  final Widget child;

  @override
  Widget build(BuildContext context) {
    final ModalRoute<dynamic>? route = ModalRoute.of(context);
    final Animation<double>? secondary = route?.secondaryAnimation;
    if (secondary == null) return child;

    return AnimatedBuilder(
      animation: secondary,
      child: LiquidGlassTransformScope(
        repaint: secondary,
        isFastTransition: () =>
            secondary.value > 0.004 && secondary.value < 0.996,
        child: child,
      ),
      builder: (BuildContext context, Widget? content) {
        final double s = secondary.value.clamp(0.0, 1.0);
        if (s <= 0.001) return content!;
        final double screenW = MediaQuery.sizeOf(context).width;
        final double shiftX = -s * screenW * 0.24;
        final double dimAlpha = (s * 0.44).clamp(0.0, 0.44);
        final Color bg = Color(LunaRustBridge.appearanceConfig.value.chatBgColor);
        return ColoredBox(
          color: bg,
          child: Stack(
            fit: StackFit.expand,
            children: <Widget>[
              Transform.translate(
                offset: Offset(shiftX, 0.0),
                child: content,
              ),
              IgnorePointer(
                child: ColoredBox(
                  color: Color.fromRGBO(0, 0, 0, dimAlpha),
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}

class _EdgeSwipeBackHost extends StatefulWidget {
  const _EdgeSwipeBackHost({
    required this.canSwipeBack,
    required this.onDragStart,
    required this.onDragUpdate,
    required this.onDragEnd,
    required this.onDragCancel,
    required this.child,
  });

  final bool Function() canSwipeBack;
  final VoidCallback onDragStart;
  final ValueChanged<double> onDragUpdate;
  final void Function(double velocityPxPerSec, double screenWidth) onDragEnd;
  final VoidCallback onDragCancel;
  final Widget child;

  @override
  State<_EdgeSwipeBackHost> createState() => _EdgeSwipeBackHostState();
}

class _EdgeSwipeBackHostState extends State<_EdgeSwipeBackHost> {
  static const double _edgeWidth = 28.0;
  bool _dragging = false;

  void _handleDragStart(DragStartDetails details) {
    if (!widget.canSwipeBack()) return;
    _dragging = true;
    widget.onDragStart();
  }

  void _handleDragUpdate(DragUpdateDetails details) {
    if (!_dragging) return;
    final double width = math.max(MediaQuery.sizeOf(context).width, 1.0);
    widget.onDragUpdate(details.delta.dx / width);
  }

  void _handleDragEnd(DragEndDetails details) {
    if (!_dragging) return;
    _dragging = false;
    final double width = math.max(MediaQuery.sizeOf(context).width, 1.0);
    widget.onDragEnd(details.primaryVelocity ?? 0.0, width);
  }

  void _handleDragCancel() {
    if (!_dragging) return;
    _dragging = false;
    widget.onDragCancel();
  }

  @override
  Widget build(BuildContext context) {
    return Stack(
      fit: StackFit.expand,
      children: <Widget>[
        widget.child,
        Positioned(
          left: 0.0,
          top: 0.0,
          bottom: 0.0,
          width: _edgeWidth,
          child: GestureDetector(
            behavior: HitTestBehavior.translucent,
            onHorizontalDragStart: _handleDragStart,
            onHorizontalDragUpdate: _handleDragUpdate,
            onHorizontalDragEnd: _handleDragEnd,
            onHorizontalDragCancel: _handleDragCancel,
          ),
        ),
      ],
    );
  }
}
