import 'dart:math' as math;
import 'dart:ui' show lerpDouble;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/services.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_measurement.dart';

class LunaActionCapsule extends StatefulWidget {
  const LunaActionCapsule({
    super.key,
    required this.anchor,
    required this.actions,
    this.animateBloom = true,
    this.retracting = false,
    this.onRetracted,
  });

  final Offset anchor;
  final List<({String label, Key? key, VoidCallback onTap})> actions;
  final bool animateBloom;
  final bool retracting;
  final VoidCallback? onRetracted;

  @override
  State<LunaActionCapsule> createState() => _LunaActionCapsuleState();
}

class _LunaActionCapsuleState extends State<LunaActionCapsule>
    with TickerProviderStateMixin {
  static const _followSpring = SpringDescription(
    mass: 1,
    stiffness: 1600,
    damping: 76,
  );

  late final _slideX = LunaSpringValue(this, 0.0, rest: 0.2);
  late final _slideY = LunaSpringValue(this, 0.0, rest: 0.2);
  late final AnimationController _bloom = AnimationController.unbounded(
    vsync: this,
    value: 1,
  );
  late final _opacity = _bloom.drive(
    Animatable<double>.fromCallback(
      (progress) => ((progress - .04) / .32).clamp(0.0, 1.0),
    ),
  );
  late final Listenable _motion = Listenable.merge([_slideX, _slideY, _bloom]);
  bool _started = false;
  bool _positioned = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_started) return;
    _started = true;
    if (widget.animateBloom && !MediaQuery.disableAnimationsOf(context)) {
      const spring = SpringDescription(mass: 1, stiffness: 340, damping: 20.5);
      _bloom.animateWith(SpringSimulation(spring, 0, 1, 2.6));
    }
  }

  @override
  void didUpdateWidget(LunaActionCapsule oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.retracting == widget.retracting) return;
    final retracting = widget.retracting;
    LunaGlassMotion.settle(
      _bloom,
      retracting ? 0 : 1,
      reverse: retracting,
      disableAnimations: MediaQuery.disableAnimationsOf(context),
    ).whenCompleteOrCancel(() {
      if (mounted && widget.retracting && _bloom.value == 0) {
        widget.onRetracted?.call();
      }
    });
  }

  @override
  void dispose() {
    _slideX.dispose();
    _slideY.dispose();
    _bloom.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final screen = MediaQuery.sizeOf(context);
    final safe = MediaQuery.paddingOf(context);
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    final scaler = MediaQuery.textScalerOf(context);
    final style = TextStyle(
      color: foreground,
      fontSize: 14,
      fontWeight: FontWeight.w600,
    );
    final widths = [
      for (final action in widget.actions)
        math
            .max(
              44,
              measureLunaTextWidth(action.label, style, textScaler: scaler) +
                  22,
            )
            .ceil(),
    ];
    const divider = .75;
    final maxWidth = math.max(1.0, screen.width - safe.horizontal - 26);
    final width = math.min(
      maxWidth,
      widths.fold(0, (total, width) => total + width) +
          divider * math.max(0, widths.length - 1),
    );
    final height = math.max(40.0, scaler.scale(14) * 1.3 + 14);
    final minLeft = safe.left + 12;
    final maxLeft = math.max(minLeft, screen.width - safe.right - width - 14);
    final left = (widget.anchor.dx - width / 2).clamp(minLeft, maxLeft);
    final minTop = safe.top + 12;
    final maxTop = math.max(
      minTop,
      screen.height -
          math.max(safe.bottom, MediaQuery.viewInsetsOf(context).bottom) -
          height -
          16,
    );
    final preferredTop = widget.anchor.dy - height - 10;
    final top = (preferredTop < minTop ? widget.anchor.dy + 34 : preferredTop)
        .clamp(minTop, maxTop);
    final snap = !_positioned || MediaQuery.disableAnimationsOf(context);
    if (_slideX.target != left || (snap && _slideX.isAnimating)) {
      _slideX.springTo(left, _followSpring, snap: snap);
    }
    if (_slideY.target != top || (snap && _slideY.isAnimating)) {
      _slideY.springTo(top, _followSpring, snap: snap);
    }
    _positioned = true;

    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme? scheme = isStandard
        ? prism.Theme.of(context).colorScheme
        : null;
    final Color dividerColor = isStandard
        ? scheme!.outlineVariant.withValues(alpha: 0.42)
        : foreground.withValues(alpha: 0.14);

    final Widget actionsRow = SizedBox(
      width: width,
      height: height,
      child: Row(
        children: [
          for (final (index, action) in widget.actions.indexed) ...[
            if (index > 0)
              Container(width: divider, height: 15, color: dividerColor),
            Expanded(
              flex: widths[index],
              child: isStandard
                  ? prism.PressSurface(
                      key: action.key,
                      fill: const Color(0x00000000),
                      shape: prism.AppShape.full,
                      childFills: true,
                      onPressed: () {
                        HapticFeedback.selectionClick();
                        action.onTap();
                      },
                      child: Center(
                        child: Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 7),
                          child: FittedBox(
                            fit: BoxFit.scaleDown,
                            child: Text(action.label, maxLines: 1, style: style),
                          ),
                        ),
                      ),
                    )
                  : LunaElasticPress(
                      pressedScale: .94,
                      child: GestureDetector(
                        key: action.key,
                        behavior: HitTestBehavior.opaque,
                        onTap: action.onTap,
                        child: Center(
                          child: Padding(
                            padding: const EdgeInsets.symmetric(horizontal: 7),
                            child: FittedBox(
                              fit: BoxFit.scaleDown,
                              child: Text(
                                action.label,
                                maxLines: 1,
                                style: style,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
            ),
          ],
        ],
      ),
    );

    final Widget surface = isStandard
        ? Material(
            type: MaterialType.transparency,
            child: DecoratedBox(
              decoration: ShapeDecoration(
                color: LunaSurface.floatingFillOf(context),
                shape: prism.AppShape.full.copyWith(
                  side: LunaSurface.floatingBorderSideOf(
                    context,
                    alwaysOnPureBlack: true,
                  ),
                ),
                shadows: LunaSurface.floatingShadowsOf(
                  context,
                  prominent: true,
                ),
              ),
              child: ClipPath(
                clipper: const ShapeBorderClipper(shape: prism.AppShape.full),
                child: actionsRow,
              ),
            ),
          )
        // The shader samples in screen coordinates, so it must repaint with
        // the capsule even when the transform reuses its composited child.
        : LiquidGlassTransformScope(
            repaint: _motion,
            child: Material(
              type: MaterialType.transparency,
              child: LiquidGlassCard(
                borderRadius: 20,
                rimIntensity: .72,
                frostStrength: 0,
                rimAngleRad: -.22,
                overlayStyle: LiquidGlassOverlayStyle.clear,
                child: actionsRow,
              ),
            ),
          );

    return Positioned(
      left: 0,
      top: 0,
      child: AnimatedBuilder(
        animation: _motion,
        builder: (context, child) {
          final stretch = _bloom.value.clamp(0.0, 1.12);
          final progress = _bloom.value.clamp(0.0, 1.0);
          return Transform(
            alignment: Alignment.bottomCenter,
            transform:
                Matrix4.diagonal3Values(
                  lerpDouble(.68, 1, stretch)!,
                  lerpDouble(.42, 1, stretch)!,
                  1,
                )..setTranslationRaw(
                  _slideX.value.clamp(minLeft, maxLeft),
                  _slideY.value.clamp(minTop, maxTop) + 12 * (1 - progress),
                  0,
                ),
            child: child,
          );
        },
        child: FadeTransition(opacity: _opacity, child: surface),
      ),
    );
  }
}
