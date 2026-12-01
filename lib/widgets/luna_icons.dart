import 'dart:math' as math;

import 'package:flutter/material.dart';

import 'package:luna/theme/luna_theme.dart';

/// Shared cohesive set of plump, rounded, cute & minimalist pure-white vector
/// glyphs and wordmark used across Luna's Liquid Glass surfaces.

class LunaPlusGlyph extends StatelessWidget {
  const LunaPlusGlyph({super.key, this.size = 18.0, this.color = LunaColors.pureWhite});

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpPlusPainter(color: color),
    );
  }
}

class _PlumpPlusPainter extends CustomPainter {
  const _PlumpPlusPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = size.width * 0.18
      ..strokeCap = StrokeCap.round
      ..isAntiAlias = true;

    final double cx = size.width * 0.5;
    final double cy = size.height * 0.5;
    final double arm = size.width * 0.42;

    canvas.drawLine(Offset(cx - arm, cy), Offset(cx + arm, cy), paint);
    canvas.drawLine(Offset(cx, cy - arm), Offset(cx, cy + arm), paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpPlusPainter oldDelegate) =>
      oldDelegate.color != color;
}

class LunaUpArrowGlyph extends StatelessWidget {
  const LunaUpArrowGlyph({super.key, this.size = 18.0, this.color = LunaColors.pureWhite});

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpUpArrowPainter(color: color),
    );
  }
}

class _PlumpUpArrowPainter extends CustomPainter {
  const _PlumpUpArrowPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = size.width * 0.18
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final double cx = size.width * 0.5;
    final double topY = size.height * 0.17;
    final double bottomY = size.height * 0.83;
    final double wingX = size.width * 0.30;
    final double wingY = size.height * 0.45;

    final Path arrow = Path()
      ..moveTo(cx, bottomY)
      ..lineTo(cx, topY + 0.6)
      ..moveTo(cx - wingX, wingY)
      ..lineTo(cx, topY)
      ..lineTo(cx + wingX, wingY);
    canvas.drawPath(arrow, paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpUpArrowPainter oldDelegate) =>
      oldDelegate.color != color;
}

class LunaPhotoGlyph extends StatelessWidget {
  const LunaPhotoGlyph({super.key, this.size = 19.0, this.color = LunaColors.pureWhite});

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpPhotoIconPainter(color: color),
    );
  }
}

class _PlumpPhotoIconPainter extends CustomPainter {
  const _PlumpPhotoIconPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = 2.15
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final RRect frame = RRect.fromRectAndRadius(
      Rect.fromLTWH(1.5, 2.0, size.width - 3.0, size.height - 4.0),
      const Radius.circular(5.2),
    );
    canvas.drawRRect(frame, paint);

    final Path hill = Path()
      ..moveTo(3.4, size.height - 4.8)
      ..quadraticBezierTo(
        size.width * 0.36,
        size.height * 0.44,
        size.width * 0.58,
        size.height * 0.66,
      )
      ..quadraticBezierTo(
        size.width * 0.72,
        size.height * 0.52,
        size.width - 3.4,
        size.height - 5.2,
      );
    canvas.drawPath(hill, paint);

    paint.style = PaintingStyle.fill;
    canvas.drawCircle(
      Offset(size.width * 0.68, size.height * 0.36),
      1.65,
      paint,
    );
  }

  @override
  bool shouldRepaint(covariant _PlumpPhotoIconPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Two-line asymmetric sidebar menu glyph (top bar longer, bottom bar shorter),
/// drawn with plump rounded cute white strokes.
class LunaMenuBarsGlyph extends StatelessWidget {
  const LunaMenuBarsGlyph({super.key, this.size = 20.0, this.color});

  final double size;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpMenuBarsPainter(
        color: color ?? LunaBackdropStyle.glassForegroundOf(context),
      ),
    );
  }
}

class _PlumpMenuBarsPainter extends CustomPainter {
  const _PlumpMenuBarsPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = 3.1
      ..strokeCap = StrokeCap.round
      ..isAntiAlias = true;

    final double left = size.width * 0.16;
    final double topRight = size.width * 0.84;
    final double bottomRight = size.width * 0.62;
    final double topY = size.height * 0.36;
    final double bottomY = size.height * 0.66;

    canvas.drawLine(Offset(left, topY), Offset(topRight, topY), paint);
    canvas.drawLine(Offset(left, bottomY), Offset(bottomRight, bottomY), paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpMenuBarsPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump rounded compose / new-chat glyph (rounded square + cute rounded pencil).
class LunaNewChatGlyph extends StatelessWidget {
  const LunaNewChatGlyph({super.key, this.size = 20.0, this.color});

  final double size;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpNewChatPainter(
        color: color ?? LunaBackdropStyle.glassForegroundOf(context),
      ),
    );
  }
}

class _PlumpNewChatPainter extends CustomPainter {
  const _PlumpNewChatPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.135
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final double pad = w * 0.14;
    final double r = w * 0.20;
    final double left = pad;
    final double right = w - pad;
    final double top = pad + h * 0.04;
    final double bottom = h - pad;

    // Rounded open box (open at top-right for the diagonal pencil).
    final Path box = Path()
      ..moveTo(w * 0.56, top)
      ..lineTo(left + r, top)
      ..quadraticBezierTo(left, top, left, top + r)
      ..lineTo(left, bottom - r)
      ..quadraticBezierTo(left, bottom, left + r, bottom)
      ..lineTo(right - r, bottom)
      ..quadraticBezierTo(right, bottom, right, bottom - r)
      ..lineTo(right, h * 0.46);
    canvas.drawPath(box, stroke);

    // Cute plump rounded diagonal pencil stroke reaching toward center.
    stroke.strokeWidth = w * 0.15;
    canvas.drawLine(
      Offset(w * 0.48, h * 0.52),
      Offset(w * 0.84, h * 0.16),
      stroke,
    );
  }

  @override
  bool shouldRepaint(covariant _PlumpNewChatPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump rounded sliders glyph for `自定义` inside the sidebar.
class LunaCustomizeGlyph extends StatelessWidget {
  const LunaCustomizeGlyph({super.key, this.size = 20.0, this.color = LunaColors.pureWhite});

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpCustomizePainter(color: color),
    );
  }
}

class _PlumpCustomizePainter extends CustomPainter {
  const _PlumpCustomizePainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint linePaint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = 2.4
      ..strokeCap = StrokeCap.round
      ..isAntiAlias = true;

    final double left = w * 0.12;
    final double right = w * 0.88;
    final double topY = h * 0.32;
    final double bottomY = h * 0.68;
    final double knobR = w * 0.145;
    final double topKnobX = w * 0.64;
    final double bottomKnobX = w * 0.36;

    // Top track split cleanly around knob.
    canvas.drawLine(Offset(left, topY), Offset(topKnobX - knobR - 0.8, topY), linePaint);
    canvas.drawLine(Offset(topKnobX + knobR + 0.8, topY), Offset(right, topY), linePaint);
    canvas.drawCircle(Offset(topKnobX, topY), knobR, linePaint);

    // Bottom track split cleanly around knob.
    canvas.drawLine(Offset(left, bottomY), Offset(bottomKnobX - knobR - 0.8, bottomY), linePaint);
    canvas.drawLine(Offset(bottomKnobX + knobR + 0.8, bottomY), Offset(right, bottomY), linePaint);
    canvas.drawCircle(Offset(bottomKnobX, bottomY), knobR, linePaint);
  }

  @override
  bool shouldRepaint(covariant _PlumpCustomizePainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump rounded gear glyph for `设置` inside the sidebar.
class LunaSettingsGearGlyph extends StatelessWidget {
  const LunaSettingsGearGlyph({
    super.key,
    this.size = 20.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpSettingsGearPainter(color: color),
    );
  }
}

class _PlumpSettingsGearPainter extends CustomPainter {
  const _PlumpSettingsGearPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double cx = w * 0.5;
    final double cy = size.height * 0.5;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = 2.15
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    const int teeth = 6;
    const double step = (math.pi * 2.0) / teeth;
    final double rIn = w * 0.285;
    final double rOut = w * 0.405;

    Offset polar(double angle, double radius) =>
        Offset(cx + math.cos(angle) * radius, cy + math.sin(angle) * radius);

    final Path gear = Path();
    for (int i = 0; i < teeth; i++) {
      final double centerAngle = i * step - math.pi * 0.5;
      final Offset valleyStart = polar(centerAngle - step * 0.30, rIn);
      final Offset toothRise = polar(centerAngle - step * 0.16, rOut);
      final Offset toothCrownCtrl = polar(centerAngle, rOut + w * 0.035);
      final Offset toothFall = polar(centerAngle + step * 0.16, rOut);
      final Offset valleyEnd = polar(centerAngle + step * 0.30, rIn);
      final Offset nextValleyStart =
          polar(centerAngle + step * 0.70, rIn);
      final Offset valleyCtrl = polar(centerAngle + step * 0.50, rIn * 0.96);

      if (i == 0) {
        gear.moveTo(valleyStart.dx, valleyStart.dy);
      }
      gear.lineTo(toothRise.dx, toothRise.dy);
      gear.quadraticBezierTo(
        toothCrownCtrl.dx,
        toothCrownCtrl.dy,
        toothFall.dx,
        toothFall.dy,
      );
      gear.lineTo(valleyEnd.dx, valleyEnd.dy);
      gear.quadraticBezierTo(
        valleyCtrl.dx,
        valleyCtrl.dy,
        nextValleyStart.dx,
        nextValleyStart.dy,
      );
    }
    gear.close();
    canvas.drawPath(gear, stroke);

    canvas.drawCircle(Offset(cx, cy), w * 0.135, stroke);
  }

  @override
  bool shouldRepaint(covariant _PlumpSettingsGearPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Custom plump, rounded, cute pure-white geometric `Luna` wordmark for the
/// top of the sidebar panel.
class LunaWordmark extends StatelessWidget {
  const LunaWordmark({super.key, this.height = 24.0, this.color = LunaColors.pureWhite});

  final double height;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      header: true,
      label: 'Luna',
      child: CustomPaint(
        size: Size(height * 3.15, height),
        painter: _LunaWordmarkPainter(color: color),
      ),
    );
  }
}

class _LunaWordmarkPainter extends CustomPainter {
  const _LunaWordmarkPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double h = size.height;
    final double s = h / 24.0;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = 3.75 * s
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final double base = 20.5 * s;
    final double xTop = 9.5 * s;
    final double capTop = 3.5 * s;

    // Combine 'L', 'u', and 'n' strokes into a single Path to minimize allocations.
    final Path wordPath = Path()
      // 'L' — soft rounded vertical stem + curved corner + cozy foot.
      ..moveTo(3.2 * s, capTop)
      ..lineTo(3.2 * s, base - 3.0 * s)
      ..quadraticBezierTo(3.2 * s, base, 6.2 * s, base)
      ..lineTo(13.2 * s, base)
      // 'u' — plump rounded bowl + rounded right stem.
      ..moveTo(20.0 * s, xTop)
      ..lineTo(20.0 * s, base - 5.2 * s)
      ..arcTo(
        Rect.fromLTRB(20.0 * s, base - 10.4 * s, 30.8 * s, base),
        math.pi,
        -math.pi,
        false,
      )
      ..lineTo(30.8 * s, xTop)
      ..moveTo(30.8 * s, base - 5.2 * s)
      ..lineTo(30.8 * s, base)
      // 'n' — plump rounded arch.
      ..moveTo(38.4 * s, base)
      ..lineTo(38.4 * s, xTop)
      ..moveTo(38.4 * s, xTop + 5.2 * s)
      ..arcTo(
        Rect.fromLTRB(38.4 * s, xTop, 49.4 * s, xTop + 10.4 * s),
        math.pi,
        math.pi,
        false,
      )
      ..lineTo(49.4 * s, base);
    canvas.drawPath(wordPath, stroke);

    // 'a' — cute round circle belly + plump right stem.
    final double aCenterX = 62.2 * s;
    final double aCenterY = (xTop + base) * 0.5;
    final double aRx = 5.4 * s;
    final double aRy = 5.4 * s;
    canvas.drawOval(
      Rect.fromCenter(
        center: Offset(aCenterX, aCenterY),
        width: aRx * 2.0,
        height: aRy * 2.0,
      ),
      stroke,
    );
    canvas.drawLine(
      Offset(aCenterX + aRx, xTop + 0.6 * s),
      Offset(aCenterX + aRx, base),
      stroke,
    );
  }

  @override
  bool shouldRepaint(covariant _LunaWordmarkPainter oldDelegate) =>
      oldDelegate.color != color;
}


/// Plump rounded left-arrow glyph for fullscreen page back buttons.
class LunaBackArrowGlyph extends StatelessWidget {
  const LunaBackArrowGlyph({
    super.key,
    this.size = 20.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpBackArrowPainter(color: color),
    );
  }
}

class _PlumpBackArrowPainter extends CustomPainter {
  const _PlumpBackArrowPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.145
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final double cy = h * 0.5;
    final Path path = Path()
      ..moveTo(w * 0.80, cy)
      ..lineTo(w * 0.22, cy)
      ..moveTo(w * 0.46, h * 0.24)
      ..lineTo(w * 0.20, cy)
      ..lineTo(w * 0.46, h * 0.76);
    canvas.drawPath(path, paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpBackArrowPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump rounded right-pointing chevron glyph for settings & picker rows.
class LunaChevronRightGlyph extends StatelessWidget {
  const LunaChevronRightGlyph({
    super.key,
    this.size = 16.0,
    this.color = const Color(0x88FFFFFF),
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpChevronRightPainter(color: color),
    );
  }
}

class _PlumpChevronRightPainter extends CustomPainter {
  const _PlumpChevronRightPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.15
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final Path path = Path()
      ..moveTo(w * 0.34, h * 0.22)
      ..lineTo(w * 0.66, h * 0.50)
      ..lineTo(w * 0.34, h * 0.78);
    canvas.drawPath(path, paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpChevronRightPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump rounded globe / endpoint glyph for `API 地址`.
class LunaGlobeLinkGlyph extends StatelessWidget {
  const LunaGlobeLinkGlyph({
    super.key,
    this.size = 20.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpGlobePainter(color: color),
    );
  }
}

class _PlumpGlobePainter extends CustomPainter {
  const _PlumpGlobePainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final double cx = w * 0.5;
    final double cy = h * 0.5;
    final double r = w * 0.37;
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.12
      ..strokeCap = StrokeCap.round
      ..isAntiAlias = true;

    canvas.drawCircle(Offset(cx, cy), r, paint);
    canvas.drawOval(
      Rect.fromCenter(center: Offset(cx, cy), width: r * 0.96, height: r * 1.96),
      paint,
    );
    canvas.drawLine(Offset(cx - r * 0.94, cy), Offset(cx + r * 0.94, cy), paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpGlobePainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump cute key glyph for `API 密钥`.
class LunaKeyGlyph extends StatelessWidget {
  const LunaKeyGlyph({
    super.key,
    this.size = 20.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpKeyPainter(color: color),
    );
  }
}

class _PlumpKeyPainter extends CustomPainter {
  const _PlumpKeyPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.13
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    canvas.drawCircle(Offset(w * 0.34, h * 0.42), w * 0.19, paint);
    final Path stem = Path()
      ..moveTo(w * 0.48, h * 0.54)
      ..lineTo(w * 0.84, h * 0.84)
      ..moveTo(w * 0.67, h * 0.70)
      ..lineTo(w * 0.78, h * 0.59)
      ..moveTo(w * 0.77, h * 0.79)
      ..lineTo(w * 0.87, h * 0.69);
    canvas.drawPath(stem, paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpKeyPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump cute stacked protocol nodes glyph for `API 协议`.
class LunaProtocolGlyph extends StatelessWidget {
  const LunaProtocolGlyph({
    super.key,
    this.size = 20.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpProtocolPainter(color: color),
    );
  }
}

class _PlumpProtocolPainter extends CustomPainter {
  const _PlumpProtocolPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final Path diamond = Path()
      ..moveTo(w * 0.50, h * 0.14)
      ..lineTo(w * 0.84, h * 0.34)
      ..lineTo(w * 0.50, h * 0.54)
      ..lineTo(w * 0.16, h * 0.34)
      ..close();
    canvas.drawPath(diamond, paint);

    final Path lower = Path()
      ..moveTo(w * 0.18, h * 0.56)
      ..lineTo(w * 0.50, h * 0.74)
      ..lineTo(w * 0.82, h * 0.56)
      ..moveTo(w * 0.24, h * 0.74)
      ..lineTo(w * 0.50, h * 0.88)
      ..lineTo(w * 0.76, h * 0.74);
    canvas.drawPath(lower, paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpProtocolPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump cute 2x2 rounded tiles glyph for `模型目录`.
class LunaCatalogGlyph extends StatelessWidget {
  const LunaCatalogGlyph({
    super.key,
    this.size = 20.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpCatalogPainter(color: color),
    );
  }
}

class _PlumpCatalogPainter extends CustomPainter {
  const _PlumpCatalogPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.12
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final double cell = w * 0.29;
    final double gap = w * 0.14;
    final double start = w * 0.14;
    final Radius r = Radius.circular(w * 0.09);

    canvas.drawRRect(RRect.fromRectAndRadius(Rect.fromLTWH(start, start, cell, cell), r), paint);
    canvas.drawRRect(RRect.fromRectAndRadius(Rect.fromLTWH(start + cell + gap, start, cell, cell), r), paint);
    canvas.drawRRect(RRect.fromRectAndRadius(Rect.fromLTWH(start, start + cell + gap, cell, cell), r), paint);
    canvas.drawCircle(
      Offset(start + cell + gap + cell * 0.5, start + cell + gap + cell * 0.5),
      cell * 0.5,
      paint,
    );
  }

  @override
  bool shouldRepaint(covariant _PlumpCatalogPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump rounded dual-arc refresh glyph for `获取模型`.
class LunaRefreshGlyph extends StatelessWidget {
  const LunaRefreshGlyph({
    super.key,
    this.size = 19.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpRefreshPainter(color: color),
    );
  }
}

class _PlumpRefreshPainter extends CustomPainter {
  const _PlumpRefreshPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.135
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final Rect rect = Rect.fromCircle(
      center: Offset(w * 0.5, h * 0.5),
      radius: w * 0.34,
    );
    canvas.drawArc(rect, -math.pi * 0.82, math.pi * 0.92, false, paint);
    canvas.drawArc(rect, math.pi * 0.18, math.pi * 0.92, false, paint);

    // Cute rounded arrow tips
    final Path tips = Path()
      ..moveTo(w * 0.72, h * 0.16)
      ..lineTo(w * 0.85, h * 0.32)
      ..lineTo(w * 0.66, h * 0.35)
      ..moveTo(w * 0.28, h * 0.84)
      ..lineTo(w * 0.15, h * 0.68)
      ..lineTo(w * 0.34, h * 0.65);
    canvas.drawPath(tips, paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpRefreshPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump cute 4-point sparkle star glyph for `主模型`.
class LunaSparkleStarGlyph extends StatelessWidget {
  const LunaSparkleStarGlyph({
    super.key,
    this.size = 20.0,
    this.color = LunaColors.sakuraPink,
    this.filled = false,
  });

  final double size;
  final Color color;
  final bool filled;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpSparkleStarPainter(color: color, filled: filled),
    );
  }
}

class _PlumpSparkleStarPainter extends CustomPainter {
  const _PlumpSparkleStarPainter({
    required this.color,
    required this.filled,
  });

  final Color color;
  final bool filled;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final double cx = w * 0.5;
    final double cy = h * 0.5;
    final double outer = w * 0.39;
    final double inner = w * 0.11;

    final Path star = Path()
      ..moveTo(cx, cy - outer)
      ..quadraticBezierTo(cx + inner, cy - inner, cx + outer, cy)
      ..quadraticBezierTo(cx + inner, cy + inner, cx, cy + outer)
      ..quadraticBezierTo(cx - inner, cy + inner, cx - outer, cy)
      ..quadraticBezierTo(cx - inner, cy - inner, cx, cy - outer)
      ..close();

    final Paint paint = Paint()
      ..color = color
      ..style = filled ? PaintingStyle.fill : PaintingStyle.stroke
      ..strokeWidth = w * 0.12
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;
    canvas.drawPath(star, paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpSparkleStarPainter oldDelegate) =>
      oldDelegate.color != color || oldDelegate.filled != filled;
}

/// Plump rounded lightning/pulse bolt glyph for `测试连接`.
class LunaPulseBoltGlyph extends StatelessWidget {
  const LunaPulseBoltGlyph({
    super.key,
    this.size = 19.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpPulseBoltPainter(color: color),
    );
  }
}

class _PlumpPulseBoltPainter extends CustomPainter {
  const _PlumpPulseBoltPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.13
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final Path bolt = Path()
      ..moveTo(w * 0.57, h * 0.13)
      ..lineTo(w * 0.24, h * 0.54)
      ..lineTo(w * 0.51, h * 0.54)
      ..lineTo(w * 0.43, h * 0.87)
      ..lineTo(w * 0.76, h * 0.46)
      ..lineTo(w * 0.49, h * 0.46)
      ..close();
    canvas.drawPath(bolt, paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpPulseBoltPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Cute rounded eye glyph for API key reveal toggle.
class LunaEyeGlyph extends StatelessWidget {
  const LunaEyeGlyph({
    super.key,
    this.size = 19.0,
    this.color = const Color(0xCCFFFFFF),
    this.obscured = true,
  });

  final double size;
  final Color color;
  final bool obscured;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpEyePainter(color: color, obscured: obscured),
    );
  }
}

class _PlumpEyePainter extends CustomPainter {
  const _PlumpEyePainter({
    required this.color,
    required this.obscured,
  });

  final Color color;
  final bool obscured;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.12
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final Path eye = Path()
      ..moveTo(w * 0.12, h * 0.50)
      ..quadraticBezierTo(w * 0.50, h * 0.16, w * 0.88, h * 0.50)
      ..quadraticBezierTo(w * 0.50, h * 0.84, w * 0.12, h * 0.50);
    canvas.drawPath(eye, stroke);

    final Paint fill = Paint()
      ..color = color
      ..style = PaintingStyle.fill
      ..isAntiAlias = true;
    canvas.drawCircle(Offset(w * 0.50, h * 0.50), w * 0.11, fill);

    if (obscured) {
      canvas.drawLine(
        Offset(w * 0.20, h * 0.80),
        Offset(w * 0.80, h * 0.20),
        stroke,
      );
    }
  }

  @override
  bool shouldRepaint(covariant _PlumpEyePainter oldDelegate) =>
      oldDelegate.color != color || oldDelegate.obscured != obscured;
}

/// Plump rounded check mark glyph.
class LunaCheckGlyph extends StatelessWidget {
  const LunaCheckGlyph({
    super.key,
    this.size = 18.0,
    this.color = LunaColors.sakuraPink,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpCheckPainter(color: color),
    );
  }
}

class _PlumpCheckPainter extends CustomPainter {
  const _PlumpCheckPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.155
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final Path check = Path()
      ..moveTo(w * 0.20, h * 0.52)
      ..lineTo(w * 0.42, h * 0.74)
      ..lineTo(w * 0.82, h * 0.28);
    canvas.drawPath(check, paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpCheckPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump rounded shield glyph for Keystore security & privacy settings.
class LunaShieldGlyph extends StatelessWidget {
  const LunaShieldGlyph({
    super.key,
    this.size = 20.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpShieldPainter(color: color),
    );
  }
}

class _PlumpShieldPainter extends CustomPainter {
  const _PlumpShieldPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final Path shield = Path()
      ..moveTo(w * 0.50, h * 0.13)
      ..quadraticBezierTo(w * 0.70, h * 0.22, w * 0.82, h * 0.24)
      ..lineTo(w * 0.82, h * 0.50)
      ..quadraticBezierTo(w * 0.82, h * 0.74, w * 0.50, h * 0.87)
      ..quadraticBezierTo(w * 0.18, h * 0.74, w * 0.18, h * 0.50)
      ..lineTo(w * 0.18, h * 0.24)
      ..quadraticBezierTo(w * 0.30, h * 0.22, w * 0.50, h * 0.13)
      ..close();
    canvas.drawPath(shield, paint);

    final Path check = Path()
      ..moveTo(w * 0.37, h * 0.51)
      ..lineTo(w * 0.47, h * 0.61)
      ..lineTo(w * 0.65, h * 0.41);
    canvas.drawPath(check, paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpShieldPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump cute storage/trash glyph for clearing caches or removing models.
class LunaTrashGlyph extends StatelessWidget {
  const LunaTrashGlyph({
    super.key,
    this.size = 18.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpTrashPainter(color: color),
    );
  }
}

class _PlumpTrashPainter extends CustomPainter {
  const _PlumpTrashPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    canvas.drawLine(Offset(w * 0.18, h * 0.28), Offset(w * 0.82, h * 0.28), paint);
    canvas.drawLine(Offset(w * 0.38, h * 0.16), Offset(w * 0.62, h * 0.16), paint);
    final Path body = Path()
      ..moveTo(w * 0.26, h * 0.28)
      ..lineTo(w * 0.31, h * 0.78)
      ..quadraticBezierTo(w * 0.32, h * 0.86, w * 0.40, h * 0.86)
      ..lineTo(w * 0.60, h * 0.86)
      ..quadraticBezierTo(w * 0.68, h * 0.86, w * 0.69, h * 0.78)
      ..lineTo(w * 0.74, h * 0.28);
    canvas.drawPath(body, paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpTrashPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump cute info-circle glyph.
class LunaInfoGlyph extends StatelessWidget {
  const LunaInfoGlyph({
    super.key,
    this.size = 20.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpInfoPainter(color: color),
    );
  }
}

class _PlumpInfoPainter extends CustomPainter {
  const _PlumpInfoPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.12
      ..strokeCap = StrokeCap.round
      ..isAntiAlias = true;

    canvas.drawCircle(Offset(w * 0.5, h * 0.5), w * 0.37, stroke);
    canvas.drawLine(Offset(w * 0.5, h * 0.46), Offset(w * 0.5, h * 0.68), stroke);
    final Paint dot = Paint()
      ..color = color
      ..style = PaintingStyle.fill
      ..isAntiAlias = true;
    canvas.drawCircle(Offset(w * 0.5, h * 0.33), w * 0.068, dot);
  }

  @override
  bool shouldRepaint(covariant _PlumpInfoPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump cute vibration/wave glyph for haptics & tactile preferences.
class LunaHapticsGlyph extends StatelessWidget {
  const LunaHapticsGlyph({
    super.key,
    this.size = 20.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpHapticsPainter(color: color),
    );
  }
}

class _PlumpHapticsPainter extends CustomPainter {
  const _PlumpHapticsPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint paint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..isAntiAlias = true;

    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromCenter(center: Offset(w * 0.5, h * 0.5), width: w * 0.34, height: h * 0.60),
        Radius.circular(w * 0.10),
      ),
      paint,
    );
    canvas.drawLine(Offset(w * 0.16, h * 0.34), Offset(w * 0.16, h * 0.66), paint);
    canvas.drawLine(Offset(w * 0.84, h * 0.34), Offset(w * 0.84, h * 0.66), paint);
  }

  @override
  bool shouldRepaint(covariant _PlumpHapticsPainter oldDelegate) =>
      oldDelegate.color != color;
}


/// Plump cute persona / character silhouette glyph for `人设`.
class LunaPersonaGlyph extends StatelessWidget {
  const LunaPersonaGlyph({
    super.key,
    this.size = 20.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpPersonaPainter(color: color),
    );
  }
}

class _PlumpPersonaPainter extends CustomPainter {
  const _PlumpPersonaPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    // Cute plump rounded head
    canvas.drawCircle(Offset(w * 0.50, h * 0.34), w * 0.185, stroke);
    // Soft rounded shoulders arc
    final Path shoulders = Path()
      ..moveTo(w * 0.18, h * 0.84)
      ..quadraticBezierTo(w * 0.22, h * 0.59, w * 0.50, h * 0.59)
      ..quadraticBezierTo(w * 0.78, h * 0.59, w * 0.82, h * 0.84);
    canvas.drawPath(shoulders, stroke);
  }

  @override
  bool shouldRepaint(covariant _PlumpPersonaPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump cute palette / appearance glyph for `外观`.
class LunaAppearanceGlyph extends StatelessWidget {
  const LunaAppearanceGlyph({
    super.key,
    this.size = 20.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpAppearancePainter(color: color),
    );
  }
}

class _PlumpAppearancePainter extends CustomPainter {
  const _PlumpAppearancePainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.12
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final Path palette = Path()
      ..moveTo(w * 0.50, h * 0.13)
      ..cubicTo(w * 0.74, h * 0.13, w * 0.88, h * 0.30, w * 0.87, h * 0.50)
      ..cubicTo(w * 0.86, h * 0.62, w * 0.76, h * 0.65, w * 0.68, h * 0.65)
      ..cubicTo(w * 0.61, h * 0.65, w * 0.58, h * 0.71, w * 0.62, h * 0.78)
      ..cubicTo(w * 0.65, h * 0.84, w * 0.59, h * 0.88, w * 0.49, h * 0.87)
      ..cubicTo(w * 0.26, h * 0.86, w * 0.13, h * 0.70, w * 0.13, h * 0.50)
      ..cubicTo(w * 0.13, h * 0.28, w * 0.28, h * 0.13, w * 0.50, h * 0.13)
      ..close();
    canvas.drawPath(palette, stroke);

    final Paint dot = Paint()
      ..color = color
      ..style = PaintingStyle.fill
      ..isAntiAlias = true;
    canvas.drawCircle(Offset(w * 0.34, h * 0.42), w * 0.062, dot);
    canvas.drawCircle(Offset(w * 0.50, h * 0.31), w * 0.062, dot);
    canvas.drawCircle(Offset(w * 0.67, h * 0.41), w * 0.062, dot);
  }

  @override
  bool shouldRepaint(covariant _PlumpAppearancePainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump cute chat-bubble glyph for bubble color settings.
class LunaBubbleGlyph extends StatelessWidget {
  const LunaBubbleGlyph({
    super.key,
    this.size = 20.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpBubblePainter(color: color),
    );
  }
}

class _PlumpBubblePainter extends CustomPainter {
  const _PlumpBubblePainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final Path bubble = Path()
      ..moveTo(w * 0.26, h * 0.74)
      ..lineTo(w * 0.18, h * 0.85)
      ..lineTo(w * 0.38, h * 0.78)
      ..lineTo(w * 0.66, h * 0.78)
      ..quadraticBezierTo(w * 0.86, h * 0.78, w * 0.86, h * 0.54)
      ..lineTo(w * 0.86, h * 0.42)
      ..quadraticBezierTo(w * 0.86, h * 0.18, w * 0.62, h * 0.18)
      ..lineTo(w * 0.38, h * 0.18)
      ..quadraticBezierTo(w * 0.14, h * 0.18, w * 0.14, h * 0.42)
      ..lineTo(w * 0.14, h * 0.54)
      ..quadraticBezierTo(w * 0.14, h * 0.70, w * 0.26, h * 0.74)
      ..close();
    canvas.drawPath(bubble, stroke);
  }

  @override
  bool shouldRepaint(covariant _PlumpBubblePainter oldDelegate) =>
      oldDelegate.color != color;
}


/// Plump cute stacked-bars / memory gauge glyph for `上下文长度` & `上下文阈值`.
class LunaContextGlyph extends StatelessWidget {
  const LunaContextGlyph({
    super.key,
    this.size = 19.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpContextPainter(color: color),
    );
  }
}

class _PlumpContextPainter extends CustomPainter {
  const _PlumpContextPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    // Rounded capsule frame + inner progress bar
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTWH(w * 0.12, h * 0.24, w * 0.76, h * 0.52),
        Radius.circular(w * 0.22),
      ),
      stroke,
    );
    canvas.drawLine(
      Offset(w * 0.28, h * 0.50),
      Offset(w * 0.66, h * 0.50),
      stroke,
    );
  }

  @override
  bool shouldRepaint(covariant _PlumpContextPainter oldDelegate) =>
      oldDelegate.color != color;
}


/// Plump cute heart-sparkle glyph for `沉浸模式` (Operit Waifu Mode).
class LunaImmersiveHeartGlyph extends StatelessWidget {
  const LunaImmersiveHeartGlyph({
    super.key,
    this.size = 19.5,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpImmersiveHeartPainter(color: color),
    );
  }
}

class _PlumpImmersiveHeartPainter extends CustomPainter {
  const _PlumpImmersiveHeartPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final Path heart = Path()
      ..moveTo(w * 0.50, h * 0.80)
      ..cubicTo(w * 0.18, h * 0.60, w * 0.14, h * 0.34, w * 0.28, h * 0.23)
      ..cubicTo(w * 0.38, h * 0.16, w * 0.47, h * 0.23, w * 0.50, h * 0.32)
      ..cubicTo(w * 0.53, h * 0.23, w * 0.62, h * 0.16, w * 0.72, h * 0.23)
      ..cubicTo(w * 0.86, h * 0.34, w * 0.82, h * 0.60, w * 0.50, h * 0.80)
      ..close();
    canvas.drawPath(heart, stroke);
  }

  @override
  bool shouldRepaint(covariant _PlumpImmersiveHeartPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump rounded wave/bulb glyph for global `思考强度`.
class LunaThinkingGlyph extends StatelessWidget {
  const LunaThinkingGlyph({
    super.key,
    this.size = 19.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpThinkingPainter(color: color),
    );
  }
}

class _PlumpThinkingPainter extends CustomPainter {
  const _PlumpThinkingPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    // Rounded concentric thought arcs + center spark dot
    final Path bulb = Path()
      ..moveTo(w * 0.34, h * 0.64)
      ..cubicTo(w * 0.18, h * 0.52, w * 0.22, h * 0.20, w * 0.50, h * 0.20)
      ..cubicTo(w * 0.78, h * 0.20, w * 0.82, h * 0.52, w * 0.66, h * 0.64)
      ..lineTo(w * 0.63, h * 0.74)
      ..lineTo(w * 0.37, h * 0.74)
      ..close();
    canvas.drawPath(bulb, stroke);
    canvas.drawLine(
      Offset(w * 0.40, h * 0.86),
      Offset(w * 0.60, h * 0.86),
      stroke,
    );
  }

  @override
  bool shouldRepaint(covariant _PlumpThinkingPainter oldDelegate) =>
      oldDelegate.color != color;
}


/// Plump cute pin glyph for pinning conversations in the sidebar.
class LunaPinGlyph extends StatelessWidget {
  const LunaPinGlyph({
    super.key,
    this.size = 18.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpPinPainter(color: color),
    );
  }
}

class _PlumpPinPainter extends CustomPainter {
  const _PlumpPinPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    // Tilted plump pushpin silhouette
    final Path head = Path()
      ..moveTo(w * 0.56, h * 0.16)
      ..lineTo(w * 0.84, h * 0.44)
      ..lineTo(w * 0.66, h * 0.54)
      ..lineTo(w * 0.58, h * 0.72)
      ..lineTo(w * 0.28, h * 0.42)
      ..lineTo(w * 0.46, h * 0.34)
      ..close();
    canvas.drawPath(head, stroke);
    canvas.drawLine(
      Offset(w * 0.43, h * 0.57),
      Offset(w * 0.20, h * 0.80),
      stroke,
    );
  }

  @override
  bool shouldRepaint(covariant _PlumpPinPainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump cute pencil/rename glyph for renaming conversations.
class LunaRenameGlyph extends StatelessWidget {
  const LunaRenameGlyph({
    super.key,
    this.size = 18.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpRenamePainter(color: color),
    );
  }
}

class _PlumpRenamePainter extends CustomPainter {
  const _PlumpRenamePainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    final Path pen = Path()
      ..moveTo(w * 0.22, h * 0.78)
      ..lineTo(w * 0.27, h * 0.58)
      ..lineTo(w * 0.68, h * 0.17)
      ..quadraticBezierTo(w * 0.75, h * 0.11, w * 0.82, h * 0.18)
      ..quadraticBezierTo(w * 0.89, h * 0.25, w * 0.83, h * 0.32)
      ..lineTo(w * 0.42, h * 0.73)
      ..close();
    canvas.drawPath(pen, stroke);
  }

  @override
  bool shouldRepaint(covariant _PlumpRenamePainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump cute archive-box glyph for archiving conversations.
class LunaArchiveGlyph extends StatelessWidget {
  const LunaArchiveGlyph({
    super.key,
    this.size = 18.0,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpArchivePainter(color: color),
    );
  }
}

class _PlumpArchivePainter extends CustomPainter {
  const _PlumpArchivePainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    // Rounded lid
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTWH(w * 0.14, h * 0.18, w * 0.72, h * 0.20),
        Radius.circular(w * 0.08),
      ),
      stroke,
    );
    // Box body
    final Path body = Path()
      ..moveTo(w * 0.20, h * 0.38)
      ..lineTo(w * 0.20, h * 0.74)
      ..quadraticBezierTo(w * 0.20, h * 0.82, w * 0.29, h * 0.82)
      ..lineTo(w * 0.71, h * 0.82)
      ..quadraticBezierTo(w * 0.80, h * 0.82, w * 0.80, h * 0.74)
      ..lineTo(w * 0.80, h * 0.38);
    canvas.drawPath(body, stroke);
    // Little handle slot
    canvas.drawLine(
      Offset(w * 0.40, h * 0.56),
      Offset(w * 0.60, h * 0.56),
      stroke,
    );
  }

  @override
  bool shouldRepaint(covariant _PlumpArchivePainter oldDelegate) =>
      oldDelegate.color != color;
}

/// Plump cute rounded bookmark-journal / memory crystal glyph for `记忆摘要`.
class LunaMemoryGlyph extends StatelessWidget {
  const LunaMemoryGlyph({
    super.key,
    this.size = 19.5,
    this.color = LunaColors.pureWhite,
  });

  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size.square(size),
      painter: _PlumpMemoryPainter(color: color),
    );
  }
}

class _PlumpMemoryPainter extends CustomPainter {
  const _PlumpMemoryPainter({required this.color});

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = w * 0.125
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..isAntiAlias = true;

    // Rounded cute memory card / notebook outline.
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTWH(w * 0.16, h * 0.14, w * 0.68, h * 0.72),
        Radius.circular(w * 0.18),
      ),
      stroke,
    );

    // Two gentle memory summary lines inside.
    canvas.drawLine(
      Offset(w * 0.32, h * 0.40),
      Offset(w * 0.68, h * 0.40),
      stroke,
    );
    canvas.drawLine(
      Offset(w * 0.32, h * 0.60),
      Offset(w * 0.56, h * 0.60),
      stroke,
    );
  }

  @override
  bool shouldRepaint(covariant _PlumpMemoryPainter oldDelegate) =>
      oldDelegate.color != color;
}
