import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';

import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_surface.dart';

class LunaGlassMotion {
  const LunaGlassMotion._();

  static const ease = Curves.easeInOutCubic;
  static const navigation = SpringDescription(
    mass: 1,
    stiffness: 360,
    damping: 37,
  );
  static const panel = SpringDescription(mass: 1, stiffness: 430, damping: 38);
  static const _tolerance = Tolerance(distance: .002, velocity: .015);

  static Duration shortDuration(BuildContext context) =>
      MediaQuery.disableAnimationsOf(context)
      ? Duration.zero
      : const Duration(milliseconds: 180);

  static TickerFuture settle(
    AnimationController controller,
    double target, {
    SpringDescription spring = panel,
    double? velocity,
    bool reverse = false,
    bool disableAnimations = false,
  }) {
    if (disableAnimations) {
      controller.value = target;
      return TickerFuture.complete();
    }
    final simulation = SpringSimulation(
      spring,
      controller.value,
      target,
      velocity ?? controller.velocity,
      tolerance: _tolerance,
      snapToEnd: true,
    );
    return reverse
        ? controller.animateBackWith(simulation)
        : controller.animateWith(simulation);
  }
}

/// Retargets from the current displacement and velocity, keeping the child's
/// layout and repaint boundary as surrounding rows move.
class LunaGlassReveal extends StatefulWidget {
  const LunaGlassReveal({super.key, required this.child, this.scaleAnchor});

  final Widget? child;

  /// Lets a rounded surface retract from its bottom edge without clipping it.
  final Alignment? scaleAnchor;

  @override
  State<LunaGlassReveal> createState() => _LunaGlassRevealState();
}

class _LunaGlassRevealState extends State<LunaGlassReveal>
    with SingleTickerProviderStateMixin {
  Widget? _content;
  late final AnimationController _motion;
  bool _fast = false;

  @override
  void initState() {
    super.initState();
    _content = widget.child;
    _motion = AnimationController(vsync: this, value: _content == null ? 0 : 1)
      ..addListener(_onMotion);
  }

  void _onMotion() {
    final moving = _motion.isAnimating;
    final bool isLiquid =
        mounted &&
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.liquidGlass;
    if (isLiquid) {
      if (moving != _fast) {
        _fast = moving;
        if (moving) {
          LiquidGlassFastMotion.enter();
        } else {
          LiquidGlassFastMotion.exit();
        }
      }
      LiquidGlassFastMotion.notifyLayoutShift();
    } else if (_fast) {
      _fast = false;
      LiquidGlassFastMotion.exit();
    }
    if (!moving && widget.child == null && _content != null) {
      setState(() => _content = null);
    }
  }

  @override
  void didUpdateWidget(LunaGlassReveal oldWidget) {
    super.didUpdateWidget(oldWidget);
    final child = widget.child;
    if (child != null) _content = child;
    if ((child == null) != (oldWidget.child == null)) {
      LunaGlassMotion.settle(
        _motion,
        child == null ? 0 : 1,
        reverse: child == null,
        disableAnimations: MediaQuery.disableAnimationsOf(context),
      );
    }
  }

  @override
  void dispose() {
    if (_fast) LiquidGlassFastMotion.exit();
    _motion.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final content = _content;
    if (content == null) return const SizedBox.shrink();
    final closing = widget.child == null;
    final body = IgnorePointer(
      ignoring: closing,
      child: ExcludeSemantics(
        excluding: closing,
        child: ExcludeFocus(
          excluding: closing,
          child: FadeTransition(
            opacity: _motion,
            child: RepaintBoundary(child: content),
          ),
        ),
      ),
    );
    if (widget.scaleAnchor case final anchor?) {
      return AnimatedBuilder(
        animation: _motion,
        child: body,
        builder: (_, child) => Align(
          alignment: anchor,
          heightFactor: _motion.value,
          child: Transform.scale(
            alignment: anchor,
            scale: .88 + .12 * _motion.value,
            child: child,
          ),
        ),
      );
    }
    return SizeTransition(
      sizeFactor: _motion,
      alignment: Alignment.topCenter,
      child: body,
    );
  }
}

/// Modal counterpart of the fullscreen glass route. The route captures the
/// caller's backdrop so a light settings page also gets light modal glass.
Future<T?> showLunaGlassPopup<T>(
  BuildContext context, {
  required WidgetBuilder builder,
  Alignment alignment = Alignment.center,
  String? barrierLabel,
  bool? requestFocus,
  Rect? anchorAbove,
  bool alignAnchorRight = false,
}) async {
  final navigator = Navigator.of(context, rootNavigator: true);
  final resolved = LunaThemeScope.of(context);
  final route = _LunaGlassPopupRoute<T>(
    builder: builder,
    alignment: alignment,
    label:
        barrierLabel ??
        MaterialLocalizations.of(context).modalBarrierDismissLabel,
    resolved: resolved,
    backdrop: LunaBackdropStyle.solidColorOf(context),
    adaptive:
        LunaBackdropStyle.glassToneOf(context) != LunaGlassTone.darkOverLight,
    reduceMotion: MediaQuery.disableAnimationsOf(context),
    requestFocus: requestFocus,
    anchorAbove: anchorAbove,
    alignAnchorRight: alignAnchorRight,
  );
  final result = await navigator.push(route);
  await route.completed;
  return result;
}

class _LunaGlassPopupRoute<T> extends PopupRoute<T> {
  _LunaGlassPopupRoute({
    required this.builder,
    required this.alignment,
    required this.label,
    required this.resolved,
    required this.backdrop,
    required this.adaptive,
    required this.reduceMotion,
    required this.anchorAbove,
    required this.alignAnchorRight,
    super.requestFocus,
  });

  final WidgetBuilder builder;
  final Alignment alignment;
  final String label;
  final LunaResolvedTheme resolved;
  final Color? backdrop;
  final bool adaptive;
  final bool reduceMotion;
  final Rect? anchorAbove;
  final bool alignAnchorRight;

  @override
  Color? get barrierColor => anchorAbove == null
      ? (resolved.surfaceStyle == LunaSurfaceStyle.standard
            ? resolved.prismTheme.colorScheme.modalScrim
            : const Color(0x90000000))
      : null;

  @override
  bool get barrierDismissible => true;

  @override
  String get barrierLabel => label;

  @override
  Duration get transitionDuration =>
      reduceMotion ? Duration.zero : const Duration(milliseconds: 320);

  @override
  TickerFuture didPush() {
    super.didPush();
    return LunaGlassMotion.settle(
      controller!,
      1,
      disableAnimations: reduceMotion,
    );
  }

  @override
  bool didPop(T? result) {
    final velocity = controller?.velocity;
    final popped = super.didPop(result);
    if (popped && controller != null) {
      LunaGlassMotion.settle(
        controller!,
        0,
        velocity: velocity,
        reverse: true,
        disableAnimations: reduceMotion,
      );
    }
    return popped;
  }

  @override
  Widget buildPage(
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
  ) {
    final child = LunaThemeScope(
      resolved: resolved,
      child: prism.Theme(
        data: resolved.prismTheme,
        child: LunaBackdropStyle(
          solidColor: backdrop,
          adaptiveGlass: adaptive,
          child: Builder(builder: builder),
        ),
      ),
    );
    final anchor = anchorAbove;
    return Material(
      type: MaterialType.transparency,
      child: anchor == null
          ? SafeArea(
              child: Align(alignment: alignment, child: child),
            )
          : CustomSingleChildLayout(
              delegate: _AboveGlassAnchor(
                anchor,
                MediaQuery.viewPaddingOf(context),
                alignAnchorRight,
              ),
              child: child,
            ),
    );
  }

  @override
  Widget buildTransitions(
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
    Widget child,
  ) => AnimatedBuilder(
    animation: animation,
    child: LiquidGlassTransformScope(
      repaint: animation,
      isFastTransition: () => animation.value > .002 && animation.value < .998,
      child: child,
    ),
    builder: (context, child) {
      final t = 1 - animation.value;
      final anchored = anchorAbove != null;
      return Transform.translate(
        offset: Offset(
          0,
          t *
              (anchored
                  ? 8
                  : alignment.y == 1
                  ? 56
                  : 22),
        ),
        child: Transform.scale(
          alignment: anchored
              ? (alignAnchorRight
                    ? Alignment.bottomRight
                    : Alignment.bottomLeft)
              : alignment,
          scale: 1 - t * .035,
          child: FadeTransition(opacity: animation, child: child),
        ),
      );
    },
  );
}

class _AboveGlassAnchor extends SingleChildLayoutDelegate {
  _AboveGlassAnchor(this.anchor, this.safe, this.alignRight);

  final Rect anchor;
  final EdgeInsets safe;
  final bool alignRight;

  @override
  BoxConstraints getConstraintsForChild(BoxConstraints constraints) =>
      BoxConstraints(
        maxWidth: math.min(292, constraints.maxWidth - safe.horizontal - 24),
        maxHeight: math.max(0, anchor.top - safe.top - 12),
      );

  @override
  Offset getPositionForChild(Size size, Size childSize) {
    final left = alignRight ? anchor.right - childSize.width : anchor.left;
    return Offset(
      left.clamp(
        safe.left + 12,
        size.width - safe.right - childSize.width - 12,
      ),
      math.max(safe.top + 6, anchor.top - childSize.height - 6),
    );
  }

  @override
  bool shouldRelayout(_AboveGlassAnchor oldDelegate) =>
      anchor != oldDelegate.anchor ||
      safe != oldDelegate.safe ||
      alignRight != oldDelegate.alignRight;
}

/// Continuously retargetable [SpringSimulation] value backed by a single
/// [Ticker], inspired by prism_ui's `_Spring`.
///
/// Unlike [AnimationController.animateWith], retargeting every pointer-move
/// frame preserves elapsed velocity and never stalls on frame zero.
class LunaSpringValue extends ChangeNotifier
    implements ValueListenable<double> {
  LunaSpringValue(TickerProvider vsync, this._value, {this.rest = 1e-3}) {
    _ticker = vsync.createTicker(_tick);
  }

  final double rest;

  late final Ticker _ticker;
  double _value;
  double _target = 0.0;
  SpringSimulation? _simulation;
  SpringDescription? _spring;
  double _now = 0.0;
  double _start = 0.0;

  @override
  double get value => _value;

  double get target => _simulation == null ? _value : _target;

  bool get isAnimating => _simulation != null;

  double get velocity => _simulation?.dx(_now - _start) ?? 0.0;

  double get acceleration {
    final spring = _spring;
    if (_simulation == null || spring == null) return 0.0;
    return (spring.stiffness * (_target - _value) - spring.damping * velocity) /
        spring.mass;
  }

  void springTo(
    double target,
    SpringDescription spring, {
    double? initialVelocity,
    bool snap = false,
  }) {
    if (snap) {
      jumpTo(target);
      return;
    }
    _simulation = SpringSimulation(
      spring,
      _value,
      target,
      initialVelocity ?? velocity,
      tolerance: Tolerance(
        distance: rest,
        velocity: rest * math.sqrt(spring.stiffness / spring.mass),
      ),
    );
    _spring = spring;
    _target = target;
    if (_ticker.isActive) {
      _start = _now;
      return;
    }
    _now = _start = 0.0;
    _ticker.start();
  }

  void jumpTo(double value) {
    _simulation = null;
    if (_ticker.isActive) _ticker.stop();
    if (_value == value) return;
    _value = value;
    notifyListeners();
  }

  void _tick(Duration elapsed) {
    _now = elapsed.inMicroseconds / Duration.microsecondsPerSecond;
    final simulation = _simulation;
    if (simulation == null) {
      _ticker.stop();
      return;
    }
    final double time = _now - _start;
    if (simulation.isDone(time)) {
      _value = _target;
      _simulation = null;
      _ticker.stop();
    } else {
      _value = simulation.x(time);
    }
    notifyListeners();
  }

  @override
  void dispose() {
    _ticker.dispose();
    super.dispose();
  }
}

/// Unified spring-physics tactile press feedback for list rows and tiles.
/// Supports mid-flight interruption and smooth elastic rebound with zero
/// layout rebuilds.
class LunaElasticPress extends StatefulWidget {
  const LunaElasticPress({
    super.key,
    required this.child,
    this.pressedScale = 0.982,
    this.enabled = true,
  });

  final Widget child;
  final double pressedScale;
  final bool enabled;

  @override
  State<LunaElasticPress> createState() => _LunaElasticPressState();
}

class _LunaElasticPressState extends State<LunaElasticPress>
    with SingleTickerProviderStateMixin {
  static const _pressSpring = SpringDescription(
    mass: 1.0,
    stiffness: 520.0,
    damping: 32.0,
  );
  static const _releaseSpring = SpringDescription(
    mass: 1.0,
    stiffness: 340.0,
    damping: 22.0,
  );

  late final LunaSpringValue _press = LunaSpringValue(this, 0.0, rest: 0.002);

  void _setPressed(bool pressed) {
    if (!widget.enabled) return;
    _press.springTo(
      pressed ? 1.0 : 0.0,
      pressed ? _pressSpring : _releaseSpring,
      snap: MediaQuery.disableAnimationsOf(context),
    );
  }

  @override
  void dispose() {
    _press.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Listener(
      behavior: HitTestBehavior.translucent,
      onPointerDown: (_) => _setPressed(true),
      onPointerUp: (_) => _setPressed(false),
      onPointerCancel: (_) => _setPressed(false),
      child: AnimatedBuilder(
        animation: _press,
        child: widget.child,
        builder: (context, child) {
          final double t = _press.value.clamp(-0.15, 1.12);
          final double scale = 1.0 - (1.0 - widget.pressedScale) * t;
          return Transform.scale(scale: scale, child: child);
        },
      ),
    );
  }
}

@immutable
class LunaFluidMenuAction<T> {
  const LunaFluidMenuAction({
    required this.value,
    required this.label,
    required this.icon,
    this.itemKey,
    this.destructive = false,
    this.enabled = true,
    this.dismissOnTap = true,
  });

  final T value;
  final String label;
  final Widget Function(Color color) icon;
  final Key? itemKey;
  final bool destructive;
  final bool enabled;
  final bool dismissOnTap;
}

/// Shows an anchored fluid Liquid Glass context menu driven by
/// [SpringSimulation], supporting smooth outflow, inflow, and mid-flight
/// interruption with backdrop-adaptive legibility.
Future<T?> showLunaFluidContextMenu<T>(
  BuildContext context, {
  required Rect anchor,
  required List<LunaFluidMenuAction<T>> actions,
  Key? menuKey,
  double maxWidth = 216.0,
  bool alignRight = false,
  bool dimBackground = true,
}) async {
  if (actions.isEmpty) return null;
  final navigator = Navigator.of(context, rootNavigator: true);
  final resolved = LunaThemeScope.of(context);
  final route = _LunaFluidMenuRoute<T>(
    anchor: anchor,
    actions: actions,
    menuKey: menuKey,
    maxWidth: maxWidth,
    alignRight: alignRight,
    dimBackground: dimBackground,
    resolved: resolved,
    backdrop: LunaBackdropStyle.solidColorOf(context),
    adaptive:
        LunaBackdropStyle.glassToneOf(context) != LunaGlassTone.darkOverLight,
    reduceMotion: MediaQuery.disableAnimationsOf(context),
  );
  final result = await navigator.push(route);
  await route.completed;
  return result;
}

class _LunaFluidMenuRoute<T> extends PopupRoute<T> {
  _LunaFluidMenuRoute({
    required this.anchor,
    required this.actions,
    required this.menuKey,
    required this.maxWidth,
    required this.alignRight,
    required this.dimBackground,
    required this.resolved,
    required this.backdrop,
    required this.adaptive,
    required this.reduceMotion,
  });

  static const SpringDescription _fluidMenuSpring = SpringDescription(
    mass: 1.0,
    stiffness: 235.0,
    damping: 20.5,
  );
  static const SpringDescription _fluidCloseSpring = SpringDescription(
    mass: 1.0,
    stiffness: 340.0,
    damping: 30.0,
  );

  final Rect anchor;
  final List<LunaFluidMenuAction<T>> actions;
  final Key? menuKey;
  final double maxWidth;
  final bool alignRight;
  final bool dimBackground;
  final LunaResolvedTheme resolved;
  final Color? backdrop;
  final bool adaptive;
  final bool reduceMotion;

  @override
  Color? get barrierColor => null;

  @override
  bool get barrierDismissible => true;

  @override
  String get barrierLabel => '关闭菜单';

  @override
  Duration get transitionDuration =>
      reduceMotion ? Duration.zero : const Duration(milliseconds: 420);

  @override
  TickerFuture didPush() {
    super.didPush();
    return LunaGlassMotion.settle(
      controller!,
      1,
      spring: _fluidMenuSpring,
      disableAnimations: reduceMotion,
    );
  }

  @override
  bool didPop(T? result) {
    final velocity = controller?.velocity;
    final popped = super.didPop(result);
    if (popped && controller != null) {
      LunaGlassMotion.settle(
        controller!,
        0,
        spring: _fluidCloseSpring,
        velocity: velocity,
        reverse: true,
        disableAnimations: reduceMotion,
      );
    }
    return popped;
  }

  @override
  Widget buildPage(
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
  ) {
    final safe = MediaQuery.paddingOf(context);
    final viewport = MediaQuery.sizeOf(context);
    final double menuHeight = actions.length * 48.0 + (actions.length - 1);
    const double gap = 10.0;
    final double width = math.min(viewport.width - 32.0, maxWidth);
    final double maxTop = math.max(
      safe.top + gap,
      viewport.height - safe.bottom - menuHeight - gap,
    );
    final bool placeAbove = anchor.bottom + gap > maxTop;
    final double top =
        (placeAbove ? anchor.top - menuHeight - gap : anchor.bottom + gap)
            .clamp(safe.top + gap, maxTop);
    final double rawLeft = alignRight
        ? anchor.right - width
        : anchor.center.dx - width * 0.5;
    final double left = rawLeft.clamp(
      safe.left + 16.0,
      math.max(safe.left + 16.0, viewport.width - safe.right - width - 16.0),
    );

    return Material(
      type: MaterialType.transparency,
      child: LunaThemeScope(
        resolved: resolved,
        child: prism.Theme(
          data: resolved.prismTheme,
          child: LunaBackdropStyle(
            solidColor: backdrop,
            adaptiveGlass: adaptive,
            child: Builder(
          builder: (context) {
            final bool isStandard =
                LunaThemeScope.surfaceStyleOf(context) ==
                LunaSurfaceStyle.standard;
            final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
            final Color ink = isStandard
                ? scheme.onSurface
                : LunaBackdropStyle.glassForegroundOf(context);
            final bool light =
                LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light;
            final Color danger = isStandard
                ? scheme.error
                : (light ? const Color(0xFF952D45) : const Color(0xFFF19CA9));
            final Color disabledInk = isStandard
                ? scheme.onSurfaceVariant.withValues(alpha: 0.45)
                : ink.withValues(alpha: light ? 0.44 : 0.40);

            final Widget menuRows = Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (int i = 0; i < actions.length; i++) ...[
                  if (i > 0) const LunaGlassCardDivider(),
                  LunaFluidMenuRow(
                    key: actions[i].itemKey,
                    icon: actions[i].icon(
                      !actions[i].enabled
                          ? disabledInk
                          : (actions[i].destructive ? danger : ink),
                    ),
                    label: actions[i].label,
                    color: !actions[i].enabled
                        ? disabledInk
                        : (actions[i].destructive ? danger : ink),
                    onTap: (actions[i].enabled && actions[i].dismissOnTap)
                        ? () => Navigator.of(context).pop(actions[i].value)
                        : null,
                  ),
                ],
              ],
            );

            final Alignment alignment = alignRight
                ? (placeAbove ? Alignment.bottomRight : Alignment.topRight)
                : (placeAbove ? Alignment.bottomCenter : Alignment.topCenter);
            final Color neutralCrystalVeil = light
                ? Colors.white.withValues(alpha: 0.24)
                : Colors.black.withValues(alpha: 0.34);
            final Widget card = isStandard
                ? LunaSurface(
                    key: menuKey,
                    level: prism.SurfaceLevel.floatingOf(scheme),
                    borderRadius: prism.AppCorner.xl,
                    borderSide: LunaSurface.floatingBorderSideOf(
                      context,
                      alwaysOnPureBlack: true,
                    ),
                    shadows: LunaSurface.floatingShadowsOf(
                      context,
                      prominent: true,
                    ),
                    child: menuRows,
                  )
                : LiquidGlassCard(
                    key: menuKey,
                    borderRadius: 24,
                    frostStrength: .54,
                    rimIntensity: .82,
                    rimAngleRad: -0.32,
                    accentTint: 0.0,
                    child: ColoredBox(color: neutralCrystalVeil, child: menuRows),
                  );

            return Stack(
              fit: StackFit.expand,
              children: [
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTap: () => Navigator.of(context).pop(),
                  child: dimBackground
                      ? CustomPaint(painter: _FluidMenuScrim(animation))
                      : const SizedBox.expand(),
                ),
                Positioned(
                  left: left,
                  top: top,
                  width: width,
                  child: AnimatedBuilder(
                    animation: animation,
                    child: LiquidGlassTransformScope(
                      repaint: animation,
                      isFastTransition: () =>
                          animation.value > .004 && animation.value < .996,
                      child: RepaintBoundary(child: card),
                    ),
                    builder: (context, child) {
                      final double v = animation.value.clamp(0.0, 1.06);
                      final double c = v.clamp(0.0, 1.0);
                      final double remaining = 1.0 - v;
                      return Transform.translate(
                        offset: Offset(
                          0.0,
                          (placeAbove ? 14.0 : -14.0) * remaining,
                        ),
                        child: Transform.scale(
                          alignment: alignment,
                          scaleX: 1.0 - 0.14 * remaining,
                          scaleY: 1.0 - 0.18 * remaining,
                          child: Opacity(
                            opacity: (c / 0.42).clamp(0.0, 1.0),
                            child: child,
                          ),
                        ),
                      );
                    },
                  ),
                ),
              ],
            );
          },
        ),
      ),
    ),
  ),
    );
  }
}

class LunaFluidMenuRow extends StatelessWidget {
  const LunaFluidMenuRow({
    super.key,
    required this.icon,
    required this.label,
    required this.color,
    required this.onTap,
  });

  final Widget icon;
  final String label;
  final Color color;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final Widget content = SizedBox(
      width: double.infinity,
      height: 48,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 16),
        child: Row(
          children: [
            SizedBox(width: 20, child: Center(child: icon)),
            const SizedBox(width: 11),
            Expanded(
              child: Text(
                label,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  color: color,
                  fontSize: 14.5,
                  fontWeight: FontWeight.w600,
                  decoration: TextDecoration.none,
                ),
              ),
            ),
          ],
        ),
      ),
    );

    if (onTap == null) {
      return GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: () {},
        child: content,
      );
    }

    return prism.PressSurface(
      fill: const Color(0x00000000),
      shape: const RoundedRectangleBorder(),
      inkColor: color,
      onPressed: () {
        HapticFeedback.selectionClick();
        onTap!();
      },
      child: content,
    );
  }
}

class _FluidMenuScrim extends CustomPainter {
  _FluidMenuScrim(this.progress) : super(repaint: progress);

  final Animation<double> progress;
  final Paint _paint = Paint();

  @override
  void paint(Canvas canvas, Size size) {
    _paint.color = Colors.black.withValues(alpha: .26 * progress.value);
    canvas.drawRect(Offset.zero & size, _paint);
  }

  @override
  bool shouldRepaint(_FluidMenuScrim oldDelegate) =>
      oldDelegate.progress != progress;
}
