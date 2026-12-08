import 'dart:math' as math;

import 'package:flutter/material.dart';

import 'package:luna/theme/luna_theme.dart';

typedef _DrawGlyph = void Function(
  Canvas canvas,
  Size size,
  Color color,
  bool variant,
);

/// Vector glyphs and the wordmark used across Luna’s Liquid Glass surfaces.
class LunaGlyph extends StatelessWidget {
  const LunaGlyph._(
    this._draw, {
    super.key,
    required this.size,
    required this.color,
    this._variant = false,
    this._wordmark = false,
  });

  const LunaGlyph.plus({
    Key? key,
    double size = 18.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawPlus, size: size, color: color, key: key);

  const LunaGlyph.minus({Key? key, double size = 18, Color? color})
    : this._(_drawMinus, size: size, color: color, key: key);

  const LunaGlyph.everyone({Key? key, double size = 22, Color? color})
    : this._(_drawEveryone, size: size, color: color, key: key);

  const LunaGlyph.upArrow({
    Key? key,
    double size = 18.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawUpArrow, size: size, color: color, key: key);

  const LunaGlyph.downArrow({Key? key, double size = 18, Color? color})
    : this._(_drawUpArrow, size: size, color: color, variant: true, key: key);

  const LunaGlyph.search({Key? key, double size = 20, Color? color})
    : this._(_drawSearch, size: size, color: color, key: key);

  const LunaGlyph.voiceWave({Key? key, double size = 24, Color? color})
    : this._(_drawVoiceWave, size: size, color: color, key: key);

  const LunaGlyph.sticker({Key? key, double size = 21, Color? color})
    : this._(_drawSticker, size: size, color: color, key: key);

  const LunaGlyph.keyboard({Key? key, double size = 21, Color? color})
    : this._(_drawKeyboard, size: size, color: color, key: key);

  const LunaGlyph.handset({Key? key, double size = 22, Color? color})
    : this._(_drawHandset, size: size, color: color, key: key);

  const LunaGlyph.album({Key? key, double size = 28, Color? color})
    : this._(_drawAlbum, size: size, color: color, key: key);

  const LunaGlyph.selectTiles({Key? key, double size = 20, Color? color})
    : this._(_drawSelectTiles, size: size, color: color, key: key);

  const LunaGlyph.photo({
    Key? key,
    double size = 19.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawPhoto, size: size, color: color, key: key);

  const LunaGlyph.menuBars({Key? key, double size = 20.0, Color? color})
    : this._(_drawMenuBars, size: size, color: color, key: key);

  const LunaGlyph.newChat({Key? key, double size = 20.0, Color? color})
    : this._(_drawNewChat, size: size, color: color, key: key);

  const LunaGlyph.customize({
    Key? key,
    double size = 20.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawCustomize, size: size, color: color, key: key);

  const LunaGlyph.settingsGear({
    Key? key,
    double size = 20.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawSettingsGear, size: size, color: color, key: key);

  const LunaGlyph.wordmark({
    Key? key,
    double height = 24.0,
    Color color = LunaColors.pureWhite,
  }) : this._(
         _drawWordmark,
         size: height,
         wordmark: true,
         color: color,
         key: key,
       );

  const LunaGlyph.backArrow({
    Key? key,
    double size = 20.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawBackArrow, size: size, color: color, key: key);

  const LunaGlyph.chevronRight({
    Key? key,
    double size = 16.0,
    Color color = const Color(0x88FFFFFF),
  }) : this._(_drawChevronRight, size: size, color: color, key: key);

  const LunaGlyph.globeLink({
    Key? key,
    double size = 20.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawGlobeLink, size: size, color: color, key: key);

  const LunaGlyph.key({
    Key? key,
    double size = 20.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawKey, size: size, color: color, key: key);

  const LunaGlyph.protocol({
    Key? key,
    double size = 20.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawProtocol, size: size, color: color, key: key);

  const LunaGlyph.catalog({
    Key? key,
    double size = 20.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawCatalog, size: size, color: color, key: key);

  const LunaGlyph.refresh({
    Key? key,
    double size = 19.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawRefresh, size: size, color: color, key: key);

  const LunaGlyph.sparkleStar({
    Key? key,
    double size = 20.0,
    Color color = LunaColors.sakuraPink,
    bool filled = false,
  }) : this._(
         _drawSparkleStar,
         variant: filled,
         size: size,
         color: color,
         key: key,
       );

  const LunaGlyph.pulseBolt({
    Key? key,
    double size = 19.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawPulseBolt, size: size, color: color, key: key);

  const LunaGlyph.eye({
    Key? key,
    double size = 19.0,
    Color color = const Color(0xCCFFFFFF),
    bool obscured = true,
  }) : this._(_drawEye, variant: obscured, size: size, color: color, key: key);

  const LunaGlyph.check({
    Key? key,
    double size = 18.0,
    Color color = LunaColors.sakuraPink,
  }) : this._(_drawCheck, size: size, color: color, key: key);

  const LunaGlyph.shield({
    Key? key,
    double size = 20.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawShield, size: size, color: color, key: key);

  const LunaGlyph.trash({
    Key? key,
    double size = 18.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawTrash, size: size, color: color, key: key);

  const LunaGlyph.info({
    Key? key,
    double size = 20.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawInfo, size: size, color: color, key: key);

  const LunaGlyph.persona({
    Key? key,
    double size = 20.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawPersona, size: size, color: color, key: key);

  const LunaGlyph.appearance({
    Key? key,
    double size = 20.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawAppearance, size: size, color: color, key: key);

  const LunaGlyph.bubble({
    Key? key,
    double size = 20.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawBubble, size: size, color: color, key: key);

  const LunaGlyph.context({
    Key? key,
    double size = 19.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawContext, size: size, color: color, key: key);

  const LunaGlyph.thinking({
    Key? key,
    double size = 19.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawThinking, size: size, color: color, key: key);

  const LunaGlyph.pin({
    Key? key,
    double size = 18.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawPin, size: size, color: color, key: key);

  const LunaGlyph.rename({
    Key? key,
    double size = 18.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawRename, size: size, color: color, key: key);

  const LunaGlyph.archive({
    Key? key,
    double size = 18.0,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawArchive, size: size, color: color, key: key);

  const LunaGlyph.memory({
    Key? key,
    double size = 19.5,
    Color color = LunaColors.pureWhite,
  }) : this._(_drawMemory, size: size, color: color, key: key);

  const LunaGlyph.chatTab({
    Key? key,
    double size = 23.0,
    Color? color,
    bool filled = false,
  }) : this._(
         _drawChatTab,
         variant: filled,
         size: size,
         color: color,
         key: key,
       );

  const LunaGlyph.momentsTab({
    Key? key,
    double size = 23.0,
    Color? color,
    bool filled = false,
  }) : this._(
         _drawMomentsTab,
         variant: filled,
         size: size,
         color: color,
         key: key,
       );

  const LunaGlyph.meTab({
    Key? key,
    double size = 23.0,
    Color? color,
    bool filled = false,
  }) : this._(_drawMeTab, variant: filled, size: size, color: color, key: key);

  const LunaGlyph.camera({Key? key, double size = 19.0, Color? color})
    : this._(_drawCamera, size: size, color: color, key: key);

  const LunaGlyph.addPerson({Key? key, double size = 19.0, Color? color})
    : this._(_drawAddPerson, size: size, color: color, key: key);

  const LunaGlyph.groupChat({Key? key, double size = 19.0, Color? color})
    : this._(_drawGroupChat, size: size, color: color, key: key);

  const LunaGlyph.copy({Key? key, double size = 18.0, Color? color})
    : this._(_drawCopy, size: size, color: color, key: key);

  const LunaGlyph.download({Key? key, double size = 19.0, Color? color})
    : this._(_drawDownload, size: size, color: color, key: key);

  const LunaGlyph.systemUpdate({Key? key, double size = 20.0, Color? color})
    : this._(_drawSystemUpdate, size: size, color: color, key: key);

  const LunaGlyph.receipt({Key? key, double size = 20.0, Color? color})
    : this._(_drawReceipt, size: size, color: color, key: key);

  const LunaGlyph.tag({Key? key, double size = 18.0, Color? color})
    : this._(_drawTag, size: size, color: color, key: key);

  const LunaGlyph.filter({Key? key, double size = 18.0, Color? color})
    : this._(_drawFilter, size: size, color: color, key: key);

  const LunaGlyph.warning({Key? key, double size = 20.0, Color? color})
    : this._(_drawWarning, size: size, color: color, key: key);

  const LunaGlyph.dot({Key? key, double size = 7.0, Color? color})
    : this._(_drawDot, size: size, color: color, key: key);

  const LunaGlyph.close({Key? key, double size = 18.0, Color? color})
    : this._(_drawClose, size: size, color: color, key: key);

  const LunaGlyph.reply({Key? key, double size = 19.0, Color? color})
    : this._(_drawReply, size: size, color: color, key: key);

  const LunaGlyph.more({Key? key, double size = 21.0, Color? color})
    : this._(_drawMore, size: size, color: color, key: key);

  const LunaGlyph.expand({
    Key? key,
    double size = 24.0,
    Color? color,
    bool expanded = false,
  }) : this._(
         _drawExpand,
         size: size,
         color: color,
         key: key,
         variant: expanded,
       );

  const LunaGlyph.proactive({Key? key, double size = 20.0, Color? color})
    : this._(_drawProactive, size: size, color: color, key: key);

  const LunaGlyph.scene({Key? key, double size = 19.0, Color? color})
    : this._(_drawScene, size: size, color: color, key: key);

  const LunaGlyph.bell({Key? key, double size = 19.0, Color? color})
    : this._(_drawBell, size: size, color: color, key: key);

  const LunaGlyph.battery({Key? key, double size = 19.0, Color? color})
    : this._(_drawBattery, size: size, color: color, key: key);

  @visibleForTesting
  bool drawsSameGlyph(LunaGlyph other) => _draw == other._draw;

  final _DrawGlyph _draw;
  final double size;
  final Color? color;
  final bool _variant;
  final bool _wordmark;

  @override
  Widget build(BuildContext context) {
    final glyph = CustomPaint(
      size: _wordmark ? Size(size * 3.15, size) : Size.square(size),
      painter: _GlyphPainter(
        _draw,
        color ?? LunaBackdropStyle.glassForegroundOf(context),
        _variant,
      ),
    );
    return _wordmark
        ? Semantics(header: true, label: 'Luna', child: glyph)
        : glyph;
  }
}

class _GlyphPainter extends CustomPainter {
  const _GlyphPainter(this.draw, this.color, this.variant);

  final _DrawGlyph draw;
  final Color color;
  final bool variant;

  @override
  void paint(Canvas canvas, Size size) => draw(canvas, size, color, variant);

  @override
  bool shouldRepaint(covariant _GlyphPainter oldDelegate) =>
      oldDelegate.draw != draw ||
      oldDelegate.color != color ||
      oldDelegate.variant != variant;
}

// Glyphs paint synchronously. Canvas records each Paint at the draw call.
final _strokePaint = Paint()..style = PaintingStyle.stroke;
final _fillPaint = Paint();

Paint _stroke(
  Color color,
  double width, {
  StrokeCap cap = StrokeCap.butt,
  StrokeJoin join = StrokeJoin.miter,
}) => _strokePaint
  ..color = color
  ..strokeWidth = width
  ..strokeCap = cap
  ..strokeJoin = join;

Paint _fill(Color color) => _fillPaint..color = color;

void _drawPlus(Canvas canvas, Size size, Color color, bool _) {
  final Paint paint = _stroke(color, size.width * 0.18, cap: StrokeCap.round);

  final double cx = size.width * 0.5;
  final double cy = size.height * 0.5;
  final double arm = size.width * 0.42;

  canvas.drawLine(Offset(cx - arm, cy), Offset(cx + arm, cy), paint);
  canvas.drawLine(Offset(cx, cy - arm), Offset(cx, cy + arm), paint);
}

void _drawMinus(Canvas canvas, Size size, Color color, bool _) {
  final w = size.width;
  canvas.drawLine(
    Offset(w * .15, w * .5),
    Offset(w * .85, w * .5),
    _stroke(color, w * .18, cap: StrokeCap.round),
  );
}

void _drawEveryone(Canvas canvas, Size size, Color color, bool _) {
  final w = size.width;
  final fill = _fill(color);
  canvas.drawCircle(Offset(w * .41, w * .30), w * .156, fill);
  canvas.drawCircle(Offset(w * .75, w * .36), w * .113, fill);
  final main = Path()
    ..moveTo(w * .12, w * .76)
    ..cubicTo(w * .12, w * .45, w * .70, w * .45, w * .70, w * .76)
    ..quadraticBezierTo(w * .70, w * .86, w * .58, w * .86)
    ..lineTo(w * .24, w * .86)
    ..quadraticBezierTo(w * .12, w * .86, w * .12, w * .76);
  final side = Path()
    ..moveTo(w * .67, w * .55)
    ..quadraticBezierTo(w * .94, w * .51, w * .94, w * .75)
    ..quadraticBezierTo(w * .94, w * .82, w * .78, w * .82)
    ..quadraticBezierTo(w * .78, w * .65, w * .67, w * .55);
  canvas.drawPath(main, fill);
  canvas.drawPath(side, fill);
}

void _drawUpArrow(Canvas canvas, Size size, Color color, bool down) {
  canvas.save();
  if (down) {
    canvas.translate(size.width, size.height);
    canvas.rotate(math.pi);
  }
  final Paint paint = _stroke(
    color,
    size.width * 0.18,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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
  canvas.restore();
}

void _drawSearch(Canvas canvas, Size size, Color color, bool _) {
  final w = size.width;
  final paint = _stroke(color, w * .135, cap: StrokeCap.round);
  canvas.drawCircle(Offset(w * .42, w * .42), w * .26, paint);
  canvas.drawLine(Offset(w * .61, w * .61), Offset(w * .85, w * .85), paint);
}

void _drawVoiceWave(Canvas canvas, Size size, Color color, bool _) {
  const halfHeights = [.108, .36, .225, .102];
  final w = size.width;
  final middle = size.height * .5;
  final paint = _stroke(color, w * .115, cap: StrokeCap.round);
  for (final (index, height) in halfHeights.indexed) {
    final x = w * (.5 + (index - 1.5) * .245);
    final extent = w * height;
    canvas.drawLine(
      Offset(x, middle - extent),
      Offset(x, middle + extent),
      paint,
    );
  }
}

void _drawSticker(Canvas canvas, Size size, Color color, bool _) {
  final w = size.width;
  final paint = _stroke(
    color,
    w * .105,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );
  canvas.drawCircle(Offset(w * .50, w * .50), w * .39, paint);
  canvas.drawCircle(Offset(w * .36, w * .42), w * .061, _fill(color));
  canvas.drawCircle(Offset(w * .64, w * .42), w * .061, _fill(color));
  canvas.drawPath(
    Path()
      ..moveTo(w * .34, w * .61)
      ..quadraticBezierTo(w * .50, w * .77, w * .66, w * .61),
    paint,
  );
}

void _drawKeyboard(Canvas canvas, Size size, Color color, bool _) {
  final w = size.width;
  final paint = _stroke(
    color,
    w * .10,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );
  canvas.drawRRect(
    RRect.fromRectAndRadius(
      Rect.fromLTWH(w * .08, w * .19, w * .84, w * .62),
      Radius.circular(w * .16),
    ),
    paint,
  );
  for (final x in [.29, .50, .71]) {
    canvas.drawCircle(Offset(w * x, w * .41), w * .054, _fill(color));
  }
  canvas.drawLine(Offset(w * .34, w * .61), Offset(w * .66, w * .61), paint);
}

void _drawHandset(Canvas canvas, Size size, Color color, bool _) {
  final w = size.width;
  final paint = _stroke(
    color,
    w * .108,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );
  final phone = Path()
    ..moveTo(w * .25, w * .12)
    ..quadraticBezierTo(w * .18, w * .10, w * .13, w * .20)
    ..cubicTo(w * .01, w * .49, w * .50, w * .99, w * .80, w * .87)
    ..quadraticBezierTo(w * .91, w * .83, w * .88, w * .75)
    ..lineTo(w * .70, w * .61)
    ..quadraticBezierTo(w * .65, w * .57, w * .60, w * .63)
    ..lineTo(w * .54, w * .68)
    ..quadraticBezierTo(w * .39, w * .60, w * .32, w * .45)
    ..lineTo(w * .38, w * .39)
    ..quadraticBezierTo(w * .44, w * .34, w * .40, w * .28)
    ..close();
  canvas.drawPath(phone, paint);
}

void _drawSelectTiles(Canvas canvas, Size size, Color color, bool _) {
  final w = size.width;
  final paint = _stroke(
    color,
    w * .098,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );
  for (final (x, y) in [(.12, .12), (.58, .12), (.12, .58)]) {
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromLTWH(w * x, w * y, w * .30, w * .30),
        Radius.circular(w * .10),
      ),
      paint,
    );
  }
  canvas.drawPath(
    Path()
      ..moveTo(w * .59, w * .76)
      ..lineTo(w * .69, w * .87)
      ..lineTo(w * .90, w * .62),
    paint,
  );
}

void _drawAlbum(Canvas canvas, Size size, Color color, bool _) {
  final w = size.width;
  final h = size.height;
  final paint = _stroke(
    color,
    w * .12,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );
  canvas.drawRRect(
    RRect.fromRectAndRadius(
      Rect.fromLTWH(w * .15, h * .18, w * .70, h * .64),
      Radius.circular(w * .16),
    ),
    paint,
  );
  final hills = Path()
    ..moveTo(w * .205, h * .755)
    ..cubicTo(w * .29, h * .66, w * .36, h * .52, w * .43, h * .54)
    ..quadraticBezierTo(w * .49, h * .55, w * .55, h * .65)
    ..quadraticBezierTo(w * .62, h * .55, w * .68, h * .61)
    ..lineTo(w * .795, h * .755);
  canvas.drawPath(hills, paint);
  canvas.drawCircle(Offset(w * .66, h * .38), w * .066, _fill(color));
}

void _drawPhoto(Canvas canvas, Size size, Color color, bool _) {
  final Paint paint = _stroke(
    color,
    2.15,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

  canvas.drawCircle(
    Offset(size.width * 0.68, size.height * 0.36),
    1.65,
    _fill(color),
  );
}

void _drawMenuBars(Canvas canvas, Size size, Color color, bool _) {
  final Paint paint = _stroke(color, 3.1, cap: StrokeCap.round);

  final double left = size.width * 0.16;
  final double topRight = size.width * 0.84;
  final double bottomRight = size.width * 0.62;
  final double topY = size.height * 0.36;
  final double bottomY = size.height * 0.66;

  canvas.drawLine(Offset(left, topY), Offset(topRight, topY), paint);
  canvas.drawLine(Offset(left, bottomY), Offset(bottomRight, bottomY), paint);
}

void _drawNewChat(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.135,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawCustomize(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint linePaint = _stroke(color, 2.4, cap: StrokeCap.round);

  final double left = w * 0.12;
  final double right = w * 0.88;
  final double topY = h * 0.32;
  final double bottomY = h * 0.68;
  final double knobR = w * 0.145;
  final double topKnobX = w * 0.64;
  final double bottomKnobX = w * 0.36;

  // Top track split cleanly around knob.
  canvas.drawLine(
    Offset(left, topY),
    Offset(topKnobX - knobR - 0.8, topY),
    linePaint,
  );
  canvas.drawLine(
    Offset(topKnobX + knobR + 0.8, topY),
    Offset(right, topY),
    linePaint,
  );
  canvas.drawCircle(Offset(topKnobX, topY), knobR, linePaint);

  // Bottom track split cleanly around knob.
  canvas.drawLine(
    Offset(left, bottomY),
    Offset(bottomKnobX - knobR - 0.8, bottomY),
    linePaint,
  );
  canvas.drawLine(
    Offset(bottomKnobX + knobR + 0.8, bottomY),
    Offset(right, bottomY),
    linePaint,
  );
  canvas.drawCircle(Offset(bottomKnobX, bottomY), knobR, linePaint);
}

void _drawSettingsGear(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double cx = w * 0.5;
  final double cy = size.height * 0.5;
  final Paint stroke = _stroke(
    color,
    2.15,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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
    final Offset nextValleyStart = polar(centerAngle + step * 0.70, rIn);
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

void _drawWordmark(Canvas canvas, Size size, Color color, bool _) {
  final double h = size.height;
  final double s = h / 24.0;
  final Paint stroke = _stroke(
    color,
    3.75 * s,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawBackArrow(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint paint = _stroke(
    color,
    w * 0.145,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

  final double cy = h * 0.5;
  final Path path = Path()
    ..moveTo(w * 0.80, cy)
    ..lineTo(w * 0.22, cy)
    ..moveTo(w * 0.46, h * 0.24)
    ..lineTo(w * 0.20, cy)
    ..lineTo(w * 0.46, h * 0.76);
  canvas.drawPath(path, paint);
}

void _drawChevronRight(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint paint = _stroke(
    color,
    w * 0.15,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

  final Path path = Path()
    ..moveTo(w * 0.34, h * 0.22)
    ..lineTo(w * 0.66, h * 0.50)
    ..lineTo(w * 0.34, h * 0.78);
  canvas.drawPath(path, paint);
}

void _drawGlobeLink(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final double cx = w * 0.5;
  final double cy = h * 0.5;
  final double r = w * 0.37;
  final Paint paint = _stroke(color, w * 0.12, cap: StrokeCap.round);

  canvas.drawCircle(Offset(cx, cy), r, paint);
  canvas.drawOval(
    Rect.fromCenter(center: Offset(cx, cy), width: r * 0.96, height: r * 1.96),
    paint,
  );
  canvas.drawLine(Offset(cx - r * 0.94, cy), Offset(cx + r * 0.94, cy), paint);
}

void _drawKey(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint paint = _stroke(
    color,
    w * 0.13,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawProtocol(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint paint = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawCatalog(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final Paint paint = _stroke(color, w * 0.12, join: StrokeJoin.round);

  final double cell = w * 0.29;
  final double gap = w * 0.14;
  final double start = w * 0.14;
  final Radius r = Radius.circular(w * 0.09);

  canvas.drawRRect(
    RRect.fromRectAndRadius(Rect.fromLTWH(start, start, cell, cell), r),
    paint,
  );
  canvas.drawRRect(
    RRect.fromRectAndRadius(
      Rect.fromLTWH(start + cell + gap, start, cell, cell),
      r,
    ),
    paint,
  );
  canvas.drawRRect(
    RRect.fromRectAndRadius(
      Rect.fromLTWH(start, start + cell + gap, cell, cell),
      r,
    ),
    paint,
  );
  canvas.drawCircle(
    Offset(start + cell + gap + cell * 0.5, start + cell + gap + cell * 0.5),
    cell * 0.5,
    paint,
  );
}

void _drawRefresh(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint paint = _stroke(
    color,
    w * 0.135,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawSparkleStar(Canvas canvas, Size size, Color color, bool filled) {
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

  final Paint paint = filled
      ? _fill(color)
      : _stroke(color, w * 0.12, join: StrokeJoin.round);
  canvas.drawPath(star, paint);
}

void _drawPulseBolt(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint paint = _stroke(
    color,
    w * 0.13,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawEye(Canvas canvas, Size size, Color color, bool obscured) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.12,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

  final Path eye = Path()
    ..moveTo(w * 0.12, h * 0.50)
    ..quadraticBezierTo(w * 0.50, h * 0.16, w * 0.88, h * 0.50)
    ..quadraticBezierTo(w * 0.50, h * 0.84, w * 0.12, h * 0.50);
  canvas.drawPath(eye, stroke);

  final Paint fill = _fill(color);
  canvas.drawCircle(Offset(w * 0.50, h * 0.50), w * 0.11, fill);

  if (obscured) {
    canvas.drawLine(
      Offset(w * 0.20, h * 0.80),
      Offset(w * 0.80, h * 0.20),
      stroke,
    );
  }
}

void _drawCheck(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint paint = _stroke(
    color,
    w * 0.155,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

  final Path check = Path()
    ..moveTo(w * 0.20, h * 0.52)
    ..lineTo(w * 0.42, h * 0.74)
    ..lineTo(w * 0.82, h * 0.28);
  canvas.drawPath(check, paint);
}

void _drawShield(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint paint = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawTrash(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint paint = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

  canvas.drawLine(
    Offset(w * 0.18, h * 0.28),
    Offset(w * 0.82, h * 0.28),
    paint,
  );
  canvas.drawLine(
    Offset(w * 0.38, h * 0.16),
    Offset(w * 0.62, h * 0.16),
    paint,
  );
  final Path body = Path()
    ..moveTo(w * 0.26, h * 0.28)
    ..lineTo(w * 0.31, h * 0.78)
    ..quadraticBezierTo(w * 0.32, h * 0.86, w * 0.40, h * 0.86)
    ..lineTo(w * 0.60, h * 0.86)
    ..quadraticBezierTo(w * 0.68, h * 0.86, w * 0.69, h * 0.78)
    ..lineTo(w * 0.74, h * 0.28);
  canvas.drawPath(body, paint);
}

void _drawInfo(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(color, w * 0.12, cap: StrokeCap.round);

  canvas.drawCircle(Offset(w * 0.5, h * 0.5), w * 0.37, stroke);
  canvas.drawLine(Offset(w * 0.5, h * 0.46), Offset(w * 0.5, h * 0.68), stroke);
  final Paint dot = _fill(color);
  canvas.drawCircle(Offset(w * 0.5, h * 0.33), w * 0.068, dot);
}

void _drawPersona(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

  // Cute plump rounded head
  canvas.drawCircle(Offset(w * 0.50, h * 0.34), w * 0.185, stroke);
  // Soft rounded shoulders arc
  final Path shoulders = Path()
    ..moveTo(w * 0.18, h * 0.84)
    ..quadraticBezierTo(w * 0.22, h * 0.59, w * 0.50, h * 0.59)
    ..quadraticBezierTo(w * 0.78, h * 0.59, w * 0.82, h * 0.84);
  canvas.drawPath(shoulders, stroke);
}

void _drawAppearance(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.12,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

  final Paint dot = _fill(color);
  canvas.drawCircle(Offset(w * 0.34, h * 0.42), w * 0.062, dot);
  canvas.drawCircle(Offset(w * 0.50, h * 0.31), w * 0.062, dot);
  canvas.drawCircle(Offset(w * 0.67, h * 0.41), w * 0.062, dot);
}

void _drawBubble(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawContext(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawThinking(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawPin(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawRename(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawArchive(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawMemory(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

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

void _drawChatTab(Canvas canvas, Size size, Color color, bool filled) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

  // Cute plump rounded chat bubble with a soft bottom-left tail.
  final Path bubble = Path()
    ..moveTo(w * 0.50, h * 0.16)
    ..cubicTo(w * 0.77, h * 0.16, w * 0.87, h * 0.31, w * 0.87, h * 0.49)
    ..cubicTo(w * 0.87, h * 0.68, w * 0.74, h * 0.80, w * 0.50, h * 0.80)
    ..cubicTo(w * 0.43, h * 0.80, w * 0.37, h * 0.79, w * 0.31, h * 0.77)
    ..quadraticBezierTo(w * 0.21, h * 0.84, w * 0.16, h * 0.82)
    ..quadraticBezierTo(w * 0.19, h * 0.75, w * 0.20, h * 0.69)
    ..cubicTo(w * 0.15, h * 0.63, w * 0.13, h * 0.56, w * 0.13, h * 0.49)
    ..cubicTo(w * 0.13, h * 0.31, w * 0.23, h * 0.16, w * 0.50, h * 0.16)
    ..close();

  if (filled) {
    canvas.drawPath(bubble, _fill(color.withValues(alpha: color.a * 0.16)));
  }
  canvas.drawPath(bubble, stroke);

  // Two cute rounded dots inside the bubble.
  final Paint dot = _fill(color);
  final double dotR = w * (filled ? 0.068 : 0.056);
  canvas.drawCircle(Offset(w * 0.39, h * 0.49), dotR, dot);
  canvas.drawCircle(Offset(w * 0.61, h * 0.49), dotR, dot);
}

void _drawMomentsTab(Canvas canvas, Size size, Color color, bool filled) {
  final double w = size.width;
  final double h = size.height;
  final double cx = w * 0.5;
  final double cy = h * 0.51;
  final Paint stroke = _stroke(
    color,
    w * (filled ? 0.124 : 0.118),
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

  // Cute, plump, thick-rounded minimalist 5-petal sakura: wide pillowy petals
  // with a soft, gentle curved sakura dimple at each tip (ZERO sharp corners
  // or spiky notches), matching chatTab & meTab's cozy rounded geometry.
  const int petals = 5;
  const double step = 2.0 * math.pi / petals;
  final double valleyR = w * 0.228;
  final double cheekR = w * 0.468;
  final double dimpleR = w * 0.372;
  final double dimpleCtrlR = w * 0.422;

  Offset polar(double angle, double radius) =>
      Offset(cx + math.cos(angle) * radius, cy + math.sin(angle) * radius);

  final Path sakura = Path();
  for (int i = 0; i < petals; i++) {
    final double centerA = i * step - math.pi * 0.5;
    final double vStartA = centerA - step * 0.5;
    final double vEndA = centerA + step * 0.5;

    final Offset vStart = polar(vStartA, valleyR);
    final Offset leftCheek = polar(centerA - step * 0.35, cheekR);
    final Offset leftTip = polar(centerA - step * 0.14, dimpleCtrlR);
    final Offset dimple = polar(centerA, dimpleR);
    final Offset rightTip = polar(centerA + step * 0.14, dimpleCtrlR);
    final Offset rightCheek = polar(centerA + step * 0.35, cheekR);
    final Offset vEnd = polar(vEndA, valleyR);

    if (i == 0) {
      sakura.moveTo(vStart.dx, vStart.dy);
    }
    sakura.cubicTo(
      leftCheek.dx,
      leftCheek.dy,
      leftTip.dx,
      leftTip.dy,
      dimple.dx,
      dimple.dy,
    );
    sakura.cubicTo(
      rightTip.dx,
      rightTip.dy,
      rightCheek.dx,
      rightCheek.dy,
      vEnd.dx,
      vEnd.dy,
    );
  }
  sakura.close();

  if (filled) {
    canvas.drawPath(sakura, _fill(color.withValues(alpha: color.a * 0.16)));
  }
  canvas.drawPath(sakura, stroke);

  // Cozy plump sakura center dot matching chatTab's inner dots.
  canvas.drawCircle(Offset(cx, cy), w * (filled ? 0.078 : 0.068), _fill(color));
}

void _drawMeTab(Canvas canvas, Size size, Color color, bool filled) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * (filled ? 0.122 : 0.115),
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

  // Cute plump circular head with a crisp breathing gap above the shoulders
  // so strokes never cross or double-blend when translucent.
  final Offset headCenter = Offset(w * 0.50, h * 0.305);
  final double headR = w * 0.148;
  if (filled) {
    canvas.drawCircle(
      headCenter,
      headR,
      _fill(color.withValues(alpha: color.a * 0.16)),
    );
  }
  canvas.drawCircle(headCenter, headR, stroke);

  // Softly rounded closed pebble-dome shoulders matching chatTab's cute fullness.
  final Path shoulders = Path()
    ..moveTo(w * 0.26, h * 0.83)
    ..quadraticBezierTo(w * 0.19, h * 0.83, w * 0.20, h * 0.76)
    ..cubicTo(w * 0.22, h * 0.635, w * 0.34, h * 0.595, w * 0.50, h * 0.595)
    ..cubicTo(w * 0.66, h * 0.595, w * 0.78, h * 0.635, w * 0.80, h * 0.76)
    ..quadraticBezierTo(w * 0.81, h * 0.83, w * 0.74, h * 0.83)
    ..close();
  if (filled) {
    canvas.drawPath(shoulders, _fill(color.withValues(alpha: color.a * 0.16)));
  }
  canvas.drawPath(shoulders, stroke);
}

void _drawCamera(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.12,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

  final Path body = Path()
    ..moveTo(w * 0.24, h * 0.30)
    ..lineTo(w * 0.34, h * 0.30)
    ..lineTo(w * 0.40, h * 0.20)
    ..lineTo(w * 0.60, h * 0.20)
    ..lineTo(w * 0.66, h * 0.30)
    ..lineTo(w * 0.76, h * 0.30)
    ..quadraticBezierTo(w * 0.86, h * 0.30, w * 0.86, h * 0.41)
    ..lineTo(w * 0.86, h * 0.70)
    ..quadraticBezierTo(w * 0.86, h * 0.80, w * 0.76, h * 0.80)
    ..lineTo(w * 0.24, h * 0.80)
    ..quadraticBezierTo(w * 0.14, h * 0.80, w * 0.14, h * 0.70)
    ..lineTo(w * 0.14, h * 0.41)
    ..quadraticBezierTo(w * 0.14, h * 0.30, w * 0.24, h * 0.30)
    ..close();
  canvas.drawPath(body, stroke);
  canvas.drawCircle(Offset(w * 0.50, h * 0.55), w * 0.14, stroke);
}

void _drawAddPerson(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

  // Cute plump head shifted slightly left to leave room for the crisp '+'.
  canvas.drawCircle(Offset(w * 0.40, h * 0.31), w * 0.155, stroke);

  // Softly rounded shoulders arc with clean breathing gap below the head.
  final Path shoulders = Path()
    ..moveTo(w * 0.14, h * 0.80)
    ..cubicTo(w * 0.16, h * 0.63, w * 0.27, h * 0.59, w * 0.40, h * 0.59)
    ..cubicTo(w * 0.53, h * 0.59, w * 0.64, h * 0.63, w * 0.66, h * 0.80);
  canvas.drawPath(shoulders, stroke);

  // Crisp rounded '+' on the right.
  final double px = w * 0.79;
  final double py = h * 0.44;
  final double arm = w * 0.135;
  canvas.drawLine(Offset(px - arm, py), Offset(px + arm, py), stroke);
  canvas.drawLine(Offset(px, py - arm), Offset(px, py + arm), stroke);
}

void _drawGroupChat(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.125,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );

  // Cute plump speech bubble matching chatTab's soft geometry.
  final Path bubble = Path()
    ..moveTo(w * 0.50, h * 0.17)
    ..cubicTo(w * 0.77, h * 0.17, w * 0.87, h * 0.31, w * 0.87, h * 0.49)
    ..cubicTo(w * 0.87, h * 0.67, w * 0.74, h * 0.79, w * 0.50, h * 0.79)
    ..cubicTo(w * 0.43, h * 0.79, w * 0.37, h * 0.78, w * 0.31, h * 0.76)
    ..quadraticBezierTo(w * 0.21, h * 0.83, w * 0.16, h * 0.81)
    ..quadraticBezierTo(w * 0.19, h * 0.74, w * 0.20, h * 0.68)
    ..cubicTo(w * 0.15, h * 0.62, w * 0.13, h * 0.56, w * 0.13, h * 0.49)
    ..cubicTo(w * 0.13, h * 0.31, w * 0.23, h * 0.17, w * 0.50, h * 0.17)
    ..close();
  canvas.drawPath(bubble, stroke);

  // Three cute mini dots symbolizing a lively multi-person group chat.
  final Paint dot = _fill(color);
  final double dotR = w * 0.052;
  canvas.drawCircle(Offset(w * 0.35, h * 0.49), dotR, dot);
  canvas.drawCircle(Offset(w * 0.50, h * 0.49), dotR, dot);
  canvas.drawCircle(Offset(w * 0.65, h * 0.49), dotR, dot);
}

void _drawCopy(Canvas canvas, Size size, Color color, bool _) {
  final s = size.width / 24;
  final paint = _stroke(color, 2 * s, cap: StrokeCap.round);
  canvas.save();
  canvas.scale(s);
  paint.strokeWidth = 1.85;
  canvas.drawRRect(
    RRect.fromLTRBR(8, 7, 20, 21, const Radius.circular(2.2)),
    paint,
  );
  canvas.drawPath(
    Path()
      ..moveTo(5, 17)
      ..quadraticBezierTo(3.5, 17, 3.5, 15.2)
      ..lineTo(3.5, 4.8)
      ..quadraticBezierTo(3.5, 3, 5.3, 3)
      ..lineTo(15, 3),
    paint,
  );
  canvas.restore();
}

void _drawDownload(Canvas canvas, Size size, Color color, bool _) =>
    _drawLowerArrow(canvas, size, color, false);

void _drawSystemUpdate(Canvas canvas, Size size, Color color, bool _) =>
    _drawLowerArrow(canvas, size, color, true);

void _drawLowerArrow(Canvas canvas, Size size, Color color, bool frame) {
  canvas.save();
  canvas.scale(size.width / 24);
  final paint = _stroke(
    color,
    2.0,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );
  canvas.drawPath(
    Path()
      ..moveTo(12, 3.4)
      ..lineTo(12, 15.3)
      ..moveTo(8.2, 11.6)
      ..lineTo(12, 15.5)
      ..lineTo(15.8, 11.6),
    paint,
  );
  canvas.drawPath(
    frame
        ? (Path()
            ..moveTo(7, 7.5)
            ..lineTo(3.7, 7.5)
            ..lineTo(3.7, 20)
            ..lineTo(20.3, 20)
            ..lineTo(20.3, 7.5)
            ..lineTo(17, 7.5))
        : (Path()
            ..moveTo(5, 20)
            ..lineTo(19, 20)),
    paint,
  );
  canvas.restore();
}

void _drawReceipt(Canvas canvas, Size size, Color color, bool _) {
  canvas.save();
  canvas.scale(size.width / 24);
  final paint = _stroke(
    color,
    1.9,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );
  canvas.drawPath(
    Path()
      ..moveTo(5.2, 21)
      ..lineTo(5.2, 3.5)
      ..lineTo(8.5, 5.3)
      ..lineTo(12, 3.5)
      ..lineTo(15.5, 5.3)
      ..lineTo(18.8, 3.5)
      ..lineTo(18.8, 21)
      ..lineTo(15.5, 19.2)
      ..lineTo(12, 21)
      ..lineTo(8.5, 19.2)
      ..close(),
    paint,
  );
  for (final y in [8.8, 12.0, 15.2]) {
    canvas.drawLine(Offset(8.8, y), Offset(15.2, y), paint);
  }
  canvas.restore();
}

void _drawTag(Canvas canvas, Size size, Color color, bool _) {
  canvas.save();
  canvas.scale(size.width / 24);
  canvas.drawPath(
    Path()
      ..moveTo(4.4, 6.5)
      ..lineTo(15.5, 6.5)
      ..quadraticBezierTo(16.6, 6.5, 17.2, 7.5)
      ..lineTo(20.5, 12)
      ..lineTo(17.2, 16.5)
      ..quadraticBezierTo(16.6, 17.5, 15.5, 17.5)
      ..lineTo(4.4, 17.5)
      ..quadraticBezierTo(3.4, 17.5, 3.4, 16.5)
      ..lineTo(3.4, 7.5)
      ..quadraticBezierTo(3.4, 6.5, 4.4, 6.5)
      ..close(),
    _stroke(color, 1.9, join: StrokeJoin.round),
  );
  canvas.restore();
}

void _drawFilter(Canvas canvas, Size size, Color color, bool _) {
  final s = size.width / 24;
  final paint = _stroke(color, 1.9 * s, cap: StrokeCap.round);
  for (final (y, half) in [(7.0, 8.0), (12.0, 5.0), (17.0, 2.0)]) {
    canvas.drawLine(
      Offset((12 - half) * s, y * s),
      Offset((12 + half) * s, y * s),
      paint,
    );
  }
}

void _drawWarning(Canvas canvas, Size size, Color color, bool _) {
  final s = size.width / 24;
  final paint = _stroke(color, 1.9 * s, cap: StrokeCap.round);
  canvas.drawCircle(Offset(12 * s, 12 * s), 8.7 * s, paint);
  canvas.drawLine(Offset(12 * s, 7.6 * s), Offset(12 * s, 12.7 * s), paint);
  canvas.drawCircle(Offset(12 * s, 16.2 * s), 1.05 * s, _fill(color));
}

void _drawDot(Canvas canvas, Size size, Color color, bool _) =>
    canvas.drawCircle(size.center(Offset.zero), size.width * .42, _fill(color));

void _drawClose(Canvas canvas, Size size, Color color, bool _) {
  final s = size.width;
  final paint = _stroke(color, .095 * s, cap: StrokeCap.round);
  canvas.drawLine(Offset(.28 * s, .28 * s), Offset(.72 * s, .72 * s), paint);
  canvas.drawLine(Offset(.72 * s, .28 * s), Offset(.28 * s, .72 * s), paint);
}

void _drawReply(Canvas canvas, Size size, Color color, bool _) {
  canvas.save();
  canvas.scale(size.width / 24);
  final paint = _stroke(
    color,
    2.1,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );
  canvas.drawPath(
    Path()
      ..moveTo(10.1, 6)
      ..lineTo(5.1, 11)
      ..lineTo(10.1, 16)
      ..moveTo(5.4, 11)
      ..lineTo(13, 11)
      ..quadraticBezierTo(19, 11, 19.5, 17.8),
    paint,
  );
  canvas.restore();
}

void _drawMore(Canvas canvas, Size size, Color color, bool _) {
  final s = size.width;
  final paint = _fill(color);
  for (final x in [.25, .50, .75]) {
    canvas.drawCircle(Offset(s * x, s / 2), s * .07, paint);
  }
}

void _drawExpand(Canvas canvas, Size size, Color color, bool expanded) {
  final s = size.width;
  final start = s * (expanded ? .58 : .42);
  final tip = s - start;
  canvas.drawPath(
    Path()
      ..moveTo(.32 * s, start)
      ..lineTo(.5 * s, tip)
      ..lineTo(.68 * s, start),
    _stroke(color, .075 * s, cap: StrokeCap.round, join: StrokeJoin.round),
  );
}

void _drawProactive(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.115,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );
  // Minimalist rounded chat-sparkle glyph representing AI reaching out first.
  final Path bubble = Path()
    ..moveTo(w * 0.46, h * 0.18)
    ..cubicTo(w * 0.22, h * 0.18, w * 0.14, h * 0.34, w * 0.14, h * 0.50)
    ..cubicTo(w * 0.14, h * 0.59, w * 0.17, h * 0.66, w * 0.22, h * 0.71)
    ..quadraticBezierTo(w * 0.21, h * 0.79, w * 0.17, h * 0.84)
    ..quadraticBezierTo(w * 0.26, h * 0.82, w * 0.34, h * 0.78)
    ..cubicTo(w * 0.39, h * 0.79, w * 0.44, h * 0.80, w * 0.49, h * 0.80)
    ..cubicTo(w * 0.72, h * 0.80, w * 0.82, h * 0.68, w * 0.84, h * 0.54);
  canvas.drawPath(bubble, stroke);

  // Outgoing 4-point sparkle star at top-right.
  final double sx = w * 0.76;
  final double sy = h * 0.25;
  final double r = w * 0.14;
  final Path star = Path()
    ..moveTo(sx, sy - r)
    ..quadraticBezierTo(sx, sy, sx + r, sy)
    ..quadraticBezierTo(sx, sy, sx, sy + r)
    ..quadraticBezierTo(sx, sy, sx - r, sy)
    ..quadraticBezierTo(sx, sy, sx, sy - r)
    ..close();
  canvas.drawPath(star, _fill(color));
}

void _drawScene(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.115,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );
  // Soft rounded pin & horizon arc representing daily living places & rhythm.
  final Path pin = Path()
    ..moveTo(w * 0.50, h * 0.84)
    ..cubicTo(w * 0.50, h * 0.84, w * 0.22, h * 0.60, w * 0.22, h * 0.41)
    ..arcToPoint(
      Offset(w * 0.78, h * 0.41),
      radius: Radius.circular(w * 0.28),
      clockwise: true,
    )
    ..cubicTo(w * 0.78, h * 0.60, w * 0.50, h * 0.84, w * 0.50, h * 0.84)
    ..close();
  canvas.drawPath(pin, stroke);
  canvas.drawCircle(Offset(w * 0.50, h * 0.41), w * 0.095, stroke);
}

void _drawBell(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.115,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );
  final Path bell = Path()
    ..moveTo(w * 0.24, h * 0.66)
    ..cubicTo(w * 0.27, h * 0.58, w * 0.27, h * 0.46, w * 0.28, h * 0.39)
    ..cubicTo(w * 0.30, h * 0.24, w * 0.39, h * 0.17, w * 0.50, h * 0.17)
    ..cubicTo(w * 0.61, h * 0.17, w * 0.70, h * 0.24, w * 0.72, h * 0.39)
    ..cubicTo(w * 0.73, h * 0.46, w * 0.73, h * 0.58, w * 0.76, h * 0.66)
    ..lineTo(w * 0.82, h * 0.71)
    ..lineTo(w * 0.18, h * 0.71)
    ..close();
  canvas.drawPath(bell, stroke);
  canvas.drawArc(
    Rect.fromCenter(
      center: Offset(w * 0.50, h * 0.73),
      width: w * 0.20,
      height: h * 0.18,
    ),
    0.15,
    math.pi - 0.30,
    false,
    stroke,
  );
}

void _drawBattery(Canvas canvas, Size size, Color color, bool _) {
  final double w = size.width;
  final double h = size.height;
  final Paint stroke = _stroke(
    color,
    w * 0.115,
    cap: StrokeCap.round,
    join: StrokeJoin.round,
  );
  canvas.drawRRect(
    RRect.fromRectAndRadius(
      Rect.fromLTWH(w * 0.14, h * 0.28, w * 0.64, h * 0.44),
      Radius.circular(w * 0.12),
    ),
    stroke,
  );
  canvas.drawLine(
    Offset(w * 0.86, h * 0.42),
    Offset(w * 0.86, h * 0.58),
    stroke,
  );
  // Subtle lightning/charge accent inside.
  final Path bolt = Path()
    ..moveTo(w * 0.48, h * 0.38)
    ..lineTo(w * 0.40, h * 0.51)
    ..lineTo(w * 0.49, h * 0.51)
    ..lineTo(w * 0.44, h * 0.62);
  canvas.drawPath(bolt, stroke);
}
