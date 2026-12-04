import 'dart:math' as math;
import 'dart:ui' show lerpDouble;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_glass_motion.dart';

class LunaActionCapsule extends StatefulWidget {
  const LunaActionCapsule({
    super.key,
    required this.anchor,
    required this.actions,
    this.animateBloom = true,
  });

  final Offset anchor;
  final List<({String label, Key? key, VoidCallback onTap})> actions;
  final bool animateBloom;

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
    final width = switch (widget.actions.length) {
      1 => 76.0,
      2 => 118.0,
      _ => 172.0,
    };
    const height = 40.0;
    const minLeft = 12.0;
    final maxLeft = math.max(minLeft, screen.width - width - 12);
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

    final foreground = LunaBackdropStyle.glassForegroundOf(context);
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
        child: FadeTransition(
          opacity: _opacity,
          // The shader samples in screen coordinates, so it must repaint with
          // the capsule even when the transform reuses its composited child.
          child: LiquidGlassTransformScope(
            repaint: _motion,
            child: Material(
              type: MaterialType.transparency,
              child: LiquidGlassCard(
                borderRadius: 20,
                rimIntensity: .72,
                frostStrength: .38,
                rimAngleRad: -.22,
                child: SizedBox(
                  width: width,
                  height: height,
                  child: Row(
                    children: [
                      for (final (index, action) in widget.actions.indexed) ...[
                        if (index > 0)
                          Container(
                            width: .75,
                            height: 15,
                            color: foreground.withValues(alpha: 0.14),
                          ),
                        Expanded(
                          child: GestureDetector(
                            key: action.key,
                            behavior: HitTestBehavior.opaque,
                            onTap: action.onTap,
                            child: Center(
                              child: Text(
                                action.label,
                                style: TextStyle(
                                  color: foreground,
                                  fontSize: 14,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                            ),
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
