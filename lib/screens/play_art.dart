part of 'play_screen.dart';

class _Panel extends StatelessWidget {
  const _Panel({
    required this.meet,
    required this.title,
    required this.active,
    required this.height,
    required this.child,
    this.trailing,
  });
  final bool meet, active;
  final double height;
  final String title;
  final Widget child;
  final Widget? trailing;
  @override
  Widget build(BuildContext context) {
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final scheme = prism.Theme.of(context).colorScheme;
    final color = Color.lerp(meet ? scheme.primary : scheme.tertiary, ink, .2)!;
    return LunaSurface(
      borderRadius: prism.AppCorner.xl,
      padding: EdgeInsets.zero,
      child: Stack(
        children: [
          Positioned.fill(
            child: IgnorePointer(
              child: RepaintBoundary(
                child: TweenAnimationBuilder<double>(
                  duration: context.motionDuration(
                    const Duration(milliseconds: 1400),
                  ),
                  tween: Tween(begin: 0, end: active ? 1 : 0),
                  curve: Curves.easeOutCubic,
                  builder: (_, t, _) =>
                      CustomPaint(painter: _PlayArt(meet, color, t)),
                ),
              ),
            ),
          ),
          ConstrainedBox(
            constraints: BoxConstraints(minHeight: height),
            child: Padding(
              padding: const EdgeInsets.fromLTRB(20, 16, 20, 20),
              child: DefaultTextStyle.merge(
                style: TextStyle(color: ink, fontSize: 15, height: 1.42),
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    ConstrainedBox(
                      constraints: const BoxConstraints(minHeight: 44),
                      child: Row(
                        children: [
                          Expanded(
                            child: Text(
                              title,
                              style: const TextStyle(
                                fontSize: 21,
                                fontWeight: FontWeight.w700,
                              ),
                            ),
                          ),
                          if (trailing != null)
                            IconTheme(
                              data: IconThemeData(color: ink),
                              child: trailing!,
                            ),
                        ],
                      ),
                    ),
                    const SizedBox(height: 20),
                    child,
                  ],
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

// Normalized to the card, with motion only on entry. No permanent shader/ticker.
class _PlayArt extends CustomPainter {
  const _PlayArt(this.meet, this.color, this.t);
  final bool meet;
  final Color color;
  final double t;
  @override
  void paint(Canvas canvas, Size size) {
    final w = size.width, h = size.height;
    final paint = Paint();
    final origin = Offset(w * .74, h * (meet ? .45 : .09));
    canvas.drawCircle(
      origin,
      w * .68,
      paint
        ..shader = RadialGradient(
          colors: [color.withValues(alpha: .16), color.withValues(alpha: 0)],
        ).createShader(Rect.fromCircle(center: origin, radius: w * .68)),
    );
    paint.shader = null;
    if (meet) {
      for (final side in [-1, 1]) {
        final path = Path()
          ..moveTo(-8, h * (.5 - side * .17))
          ..cubicTo(
            w * .31,
            h * (.52 + side * .43),
            w * .68,
            h * (.47 - side * .29),
            w + 10,
            h * (.47 + side * .09),
          );
        canvas.drawPath(
          path,
          paint
            ..style = PaintingStyle.stroke
            ..strokeWidth = 1.35
            ..color = color.withValues(alpha: .34),
        );
        final curve = path.computeMetrics().first;
        final dot = curve
            .getTangentForOffset(curve.length * (.54 + side * (.32 - .25 * t)))!
            .position;
        for (final r in [25.0, 14.0, 6.0]) {
          canvas.drawCircle(
            dot,
            r,
            paint
              ..style = PaintingStyle.fill
              ..color = color.withValues(alpha: r == 6 ? .9 : .12),
          );
        }
      }
    } else {
      final center = w * .68;
      final gap = w * (.03 + .17 * t);
      for (final side in [-1, 1]) {
        final edge = center + side * gap;
        final beam = Path()
          ..moveTo(edge, 0)
          ..lineTo(center + side * w * .06, h * .49)
          ..lineTo(center - side * w * .32, h * .49)
          ..close();
        canvas.drawPath(
          beam,
          paint
            ..shader = LinearGradient(
              begin: Alignment.topCenter,
              end: Alignment.bottomCenter,
              colors: [color.withValues(alpha: .2), color.withValues(alpha: 0)],
            ).createShader(beam.getBounds()),
        );
        paint.shader = null;
        for (var i = 0; i < 5; i++) {
          final x = edge + side * i * 13;
          canvas.drawPath(
            Path()
              ..moveTo(x, 0)
              ..quadraticBezierTo(
                x,
                h * .24,
                center + side * (w * .45 + i * 10),
                h * .36,
              )
              ..lineTo(center + side * (w * .45 + i * 10 + 10), h * .4)
              ..quadraticBezierTo(x + side * 9, h * .22, x + side * 10, 0)
              ..close(),
            paint..color = color.withValues(alpha: .08),
          );
        }
      }
      canvas.drawOval(
        Rect.fromCenter(
          center: Offset(center, h * .385),
          width: w * .36,
          height: h * .04,
        ),
        paint..color = color.withValues(alpha: .13),
      );
    }
  }

  @override
  bool shouldRepaint(_PlayArt old) =>
      meet != old.meet || color != old.color || t != old.t;
}
