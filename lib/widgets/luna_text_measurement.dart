import 'package:flutter/painting.dart';

double measureLunaTextWidth(
  String text,
  TextStyle style, {
  TextScaler textScaler = TextScaler.noScaling,
}) => TextPainter.computeWidth(
  text: TextSpan(text: text, style: style),
  maxLines: 1,
  textDirection: TextDirection.ltr,
  textScaler: textScaler,
);
