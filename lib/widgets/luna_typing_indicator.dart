import 'dart:math' as math;

import 'package:flutter/widgets.dart';
import 'package:luna/theme/luna_theme.dart';

class LunaTypingIndicator extends StatefulWidget {
  const LunaTypingIndicator({
    super.key,
    required this.active,
    this.opacity = 1,
  });

  final bool active;
  final double opacity;

  @override
  State<LunaTypingIndicator> createState() => _LunaTypingIndicatorState();
}

class _LunaTypingIndicatorState extends State<LunaTypingIndicator>
    with SingleTickerProviderStateMixin, WidgetsBindingObserver {
  late final AnimationController _phase = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 1240),
  );
  bool _reduceMotion = false;
  bool _tickersEnabled = true;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _reduceMotion = MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    _tickersEnabled = TickerMode.valuesOf(context).enabled;
    _syncMotion();
  }

  @override
  void didUpdateWidget(covariant LunaTypingIndicator oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.active != widget.active) _syncMotion();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) => _syncMotion();

  void _syncMotion() {
    final state = WidgetsBinding.instance.lifecycleState;
    final visible = state == null || state == AppLifecycleState.resumed;
    if (widget.active && !_reduceMotion && _tickersEnabled && visible) {
      if (!_phase.isAnimating) _phase.repeat();
    } else {
      _phase.stop();
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _phase.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return RepaintBoundary(
      child: CustomPaint(
        size: const Size(19.0, 4.2),
        painter: _TypingHighlightPainter(
          phase: _reduceMotion ? null : _phase,
          textDirection: Directionality.of(context),
          color: LunaBackdropStyle.glassForegroundOf(context),
          opacity: widget.opacity,
        ),
      ),
    );
  }
}

class _TypingHighlightPainter extends CustomPainter {
  _TypingHighlightPainter({
    required this.phase,
    required this.textDirection,
    required this.color,
    required this.opacity,
  }) : super(repaint: phase);

  final Animation<double>? phase;
  final TextDirection textDirection;
  final Color color;
  final double opacity;
  final Paint _paint = Paint();

  @override
  void paint(Canvas canvas, Size size) {
    const double sweep = 0.48;
    const double stagger = 0.135;
    final double? progress = phase?.value;
    final double direction = textDirection == TextDirection.ltr ? 1 : -1;
    for (int index = 0; index < 3; index++) {
      double glow = 0.30;
      if (progress != null) {
        final double local = (progress - index * stagger) % 1.0;
        // Each highlight fades all the way back to its base before the loop.
        glow = local < sweep
            ? 0.5 - 0.5 * math.cos(2 * math.pi * local / sweep)
            : 0.0;
      }
      final center = Offset(
        size.width / 2 + (index - 1) * 6.0 * direction,
        size.height / 2,
      );
      final shape = RRect.fromRectAndRadius(
        Rect.fromCenter(center: center, width: 2.8 + 1.4 * glow, height: 2.4),
        const Radius.circular(1.2),
      );
      _paint.color = color.withValues(alpha: (0.30 + 0.42 * glow) * opacity);
      canvas.drawRRect(shape, _paint);
    }
  }

  @override
  bool shouldRepaint(covariant _TypingHighlightPainter oldDelegate) =>
      oldDelegate.phase != phase ||
      oldDelegate.textDirection != textDirection ||
      oldDelegate.color != color ||
      oldDelegate.opacity != opacity;
}
