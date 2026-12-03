import 'dart:math' as math;
import 'dart:ui' show lerpDouble;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';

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
    with SingleTickerProviderStateMixin {
  late final AnimationController _bloom = AnimationController.unbounded(
    vsync: this,
    value: 1,
  );
  late final _opacity = _bloom.drive(
    Animatable<double>.fromCallback(
      (progress) => ((progress - .04) / .32).clamp(0.0, 1.0),
    ),
  );
  bool _started = false;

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
    final left = (widget.anchor.dx - width / 2).clamp(
      12.0,
      math.max(12, screen.width - width - 12),
    );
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

    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    return Positioned(
      left: left.toDouble(),
      top: top,
      child: FadeTransition(
        opacity: _opacity,
        child: AnimatedBuilder(
          animation: _bloom,
          builder: (context, child) {
            final stretch = _bloom.value.clamp(0.0, 1.12);
            final progress = _bloom.value.clamp(0.0, 1.0);
            return Transform(
              alignment: Alignment.bottomCenter,
              transform: Matrix4.diagonal3Values(
                lerpDouble(.68, 1, stretch)!,
                lerpDouble(.42, 1, stretch)!,
                1,
              )..setTranslationRaw(0, 12 * (1 - progress), 0),
              child: child,
            );
          },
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
    );
  }
}
