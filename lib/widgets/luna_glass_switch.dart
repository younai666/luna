import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/services.dart';

import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_glass_motion.dart';

/// Spring-physics Liquid Glass toggle switch matching Luna's tactile motion.
///
/// The thumb glides between states using an interruptible [SpringSimulation],
/// gently stretches along its motion axis while sliding, and squishes slightly
/// on pointer press.
class LunaGlassSwitch extends StatefulWidget {
  const LunaGlassSwitch({
    super.key,
    required this.value,
    required this.onChanged,
    this.enabled = true,
    this.semanticsLabel,
  });

  final bool value;
  final ValueChanged<bool>? onChanged;
  final bool enabled;
  final String? semanticsLabel;

  @override
  State<LunaGlassSwitch> createState() => _LunaGlassSwitchState();
}

class _LunaGlassSwitchState extends State<LunaGlassSwitch>
    with TickerProviderStateMixin {
  static const double _width = 50.0;
  static const double _height = 30.0;
  static const double _thumbSize = 24.0;
  static const double _trackPadding = 3.0;

  static const SpringDescription _slideSpring = SpringDescription(
    mass: 1.0,
    stiffness: 420.0,
    damping: 27.0,
  );
  static const SpringDescription _pressSpring = SpringDescription(
    mass: 1.0,
    stiffness: 520.0,
    damping: 30.0,
  );

  late final LunaSpringValue _position = LunaSpringValue(
    this,
    widget.value ? 1.0 : 0.0,
    rest: 0.002,
  );
  late final LunaSpringValue _press = LunaSpringValue(this, 0.0, rest: 0.002);
  late final Listenable _paint = Listenable.merge(<Listenable>[
    _position,
    _press,
  ]);

  @override
  void didUpdateWidget(covariant LunaGlassSwitch oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.value != widget.value) {
      _position.springTo(
        widget.value ? 1.0 : 0.0,
        _slideSpring,
        snap: MediaQuery.disableAnimationsOf(context),
      );
    }
  }

  @override
  void dispose() {
    _position.dispose();
    _press.dispose();
    super.dispose();
  }

  void _setPressed(bool pressed) {
    if (!widget.enabled || widget.onChanged == null) return;
    _press.springTo(
      pressed ? 1.0 : 0.0,
      _pressSpring,
      snap: MediaQuery.disableAnimationsOf(context),
    );
  }

  void _handleTap() {
    if (!widget.enabled || widget.onChanged == null) return;
    HapticFeedback.selectionClick();
    widget.onChanged!(!widget.value);
  }

  @override
  Widget build(BuildContext context) {
    final bool active = widget.enabled && widget.onChanged != null;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final bool isLight =
        LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light;
    final Color accent = Theme.of(context).colorScheme.primary;
    final Color offTrack = foreground.withValues(alpha: isLight ? 0.14 : 0.18);
    final Color onTrack = accent.withValues(alpha: isLight ? 0.84 : 0.78);
    final Color rimColor = foreground.withValues(alpha: isLight ? 0.18 : 0.24);

    return Semantics(
      toggled: widget.value,
      enabled: active,
      label: widget.semanticsLabel,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTapDown: (_) => _setPressed(true),
        onTapUp: (_) => _setPressed(false),
        onTapCancel: () => _setPressed(false),
        onTap: active ? _handleTap : null,
        child: Opacity(
          opacity: active ? 1.0 : 0.48,
          child: SizedBox(
            width: _width,
            height: _height,
            child: AnimatedBuilder(
              animation: _paint,
              builder: (BuildContext context, _) {
                final double t = _position.value.clamp(0.0, 1.0);
                final double pressT = _press.value.clamp(-0.1, 1.1);
                final double velocityStretch =
                    (_position.velocity.abs() * 0.035).clamp(0.0, 0.24);
                final double pressStretch = (pressT * 0.16).clamp(0.0, 0.16);
                final double thumbW =
                    _thumbSize * (1.0 + velocityStretch + pressStretch);
                final double thumbH = _thumbSize * (1.0 - pressT * 0.06);
                final double travel = _width - _trackPadding * 2 - thumbW;
                final double left = _trackPadding + travel * t;
                final double top = (_height - thumbH) * 0.5;

                return CustomPaint(
                  painter: _LunaSwitchPainter(
                    trackColor: Color.lerp(offTrack, onTrack, t)!,
                    rimColor: rimColor,
                    thumbRect: RRect.fromRectAndRadius(
                      Rect.fromLTWH(left, top, thumbW, thumbH),
                      Radius.circular(thumbH * 0.5),
                    ),
                    thumbShadowAlpha: isLight ? 0.18 : 0.34,
                  ),
                );
              },
            ),
          ),
        ),
      ),
    );
  }
}

class _LunaSwitchPainter extends CustomPainter {
  const _LunaSwitchPainter({
    required this.trackColor,
    required this.rimColor,
    required this.thumbRect,
    required this.thumbShadowAlpha,
  });

  final Color trackColor;
  final Color rimColor;
  final RRect thumbRect;
  final double thumbShadowAlpha;

  @override
  void paint(Canvas canvas, Size size) {
    final RRect track = RRect.fromRectAndRadius(
      Offset.zero & size,
      Radius.circular(size.height * 0.5),
    );
    canvas.drawRRect(track, Paint()..color = trackColor);
    canvas.drawRRect(
      track.deflate(0.45),
      Paint()
        ..color = rimColor
        ..style = PaintingStyle.stroke
        ..strokeWidth = 0.9,
    );

    final RRect shadowRect = thumbRect.shift(const Offset(0.0, 1.4));
    canvas.drawRRect(
      shadowRect,
      Paint()
        ..color = Colors.black.withValues(alpha: thumbShadowAlpha)
        ..maskFilter = const ui.MaskFilter.blur(ui.BlurStyle.normal, 2.4),
    );
    canvas.drawRRect(thumbRect, Paint()..color = Colors.white);
  }

  @override
  bool shouldRepaint(covariant _LunaSwitchPainter oldDelegate) =>
      oldDelegate.trackColor != trackColor ||
      oldDelegate.rimColor != rimColor ||
      oldDelegate.thumbRect != thumbRect ||
      oldDelegate.thumbShadowAlpha != thumbShadowAlpha;
}
