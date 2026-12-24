import 'dart:collection';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:prism_ui/icons/icons.dart' as prism_icons;

/// Unified 24×24 stroke-weight (`1.8`) vector glyph definitions built on
/// `prism_ui`'s [prism_icons.Glyph] engine.
abstract final class LunaGlyphs {
  static const prism_icons.Glyph plus = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4.4, 12),
      prism_icons.GlyphVertex(19.6, 12),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(12, 4.4),
      prism_icons.GlyphVertex(12, 19.6),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph minus = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4.4, 12),
      prism_icons.GlyphVertex(19.6, 12),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph everyone = prism_icons.Glyph([
    prism_icons.GlyphCircle(9.5, 8.2, 3.2),
    prism_icons.GlyphPath(
      'M3.6 19.2C3.6 15.8 6.2 13.8 9.5 13.8C12.8 13.8 15.4 15.8 15.4 19.2Z',
    ),
    prism_icons.GlyphCircle(16.8, 9.4, 2.3, role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPath(
      'M16.4 14.3C18.8 14.4 20.6 16.0 20.6 18.8',
      role: prism_icons.GlyphRole.line,
    ),
  ]);

  static const prism_icons.Glyph upArrow = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(12, 19.2),
      prism_icons.GlyphVertex(12, 4.8),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(5.4, 11.2),
      prism_icons.GlyphVertex(12, 4.6, 0.5),
      prism_icons.GlyphVertex(18.6, 11.2),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph downArrow = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(12, 4.8),
      prism_icons.GlyphVertex(12, 19.2),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(5.4, 12.8),
      prism_icons.GlyphVertex(12, 19.4, 0.5),
      prism_icons.GlyphVertex(18.6, 12.8),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph search = prism_icons.Glyphs.search;

  static const prism_icons.Glyph voiceWave = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4.5, 10),
      prism_icons.GlyphVertex(4.5, 14),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(9.5, 5),
      prism_icons.GlyphVertex(9.5, 19),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(14.5, 7.6),
      prism_icons.GlyphVertex(14.5, 16.4),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(19.5, 10.2),
      prism_icons.GlyphVertex(19.5, 13.8),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph sticker = prism_icons.Glyph([
    prism_icons.GlyphCircle(12, 12, 8.6),
    prism_icons.GlyphCircle(
      9.1,
      10.4,
      1.05,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
    prism_icons.GlyphCircle(
      14.9,
      10.4,
      1.05,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
    prism_icons.GlyphPath(
      'M8.6 14.3C9.6 15.8 10.7 16.4 12 16.4C13.3 16.4 14.4 15.8 15.4 14.3',
      role: prism_icons.GlyphRole.detail,
    ),
  ]);

  static const prism_icons.Glyph keyboard = prism_icons.Glyph([
    prism_icons.GlyphBox(3, 5.5, 21, 18.5, 3),
    prism_icons.GlyphCircle(
      7.6,
      10.2,
      0.95,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
    prism_icons.GlyphCircle(
      12,
      10.2,
      0.95,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
    prism_icons.GlyphCircle(
      16.4,
      10.2,
      0.95,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(8.2, 14.6),
      prism_icons.GlyphVertex(15.8, 14.6),
    ], role: prism_icons.GlyphRole.detail),
  ]);

  static const play = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M6.5 5.6C6.5 4.2 7.6 3.8 8.8 4.5L19 10.8C20 11.4 20 12.6 19 13.2L8.8 19.5C7.6 20.2 6.5 19.8 6.5 18.4Z',
    ),
  ]);
  static const stop = prism_icons.Glyph([
    prism_icons.GlyphBox(5, 5, 19, 19, 3),
  ]);
  static const captions = prism_icons.Glyph([
    prism_icons.GlyphBox(2.5, 5, 21.5, 19, 3.4),
    prism_icons.GlyphPath(
      'M6.5 10L10 10M13.5 10L17.5 10M6.5 14L17.5 14',
      role: prism_icons.GlyphRole.detail,
    ),
  ]);
  static const microphone = prism_icons.Glyph([
    prism_icons.GlyphBox(8.6, 2.5, 15.4, 14, 3.4),
    prism_icons.GlyphPath(
      'M5.2 11C5.2 20.1 18.8 20.1 18.8 11M12 18L12 21.5',
      role: prism_icons.GlyphRole.line,
    ),
  ]);
  static const muted = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M9 5.6C9.5 1.5 15.4 1.5 15.4 6L15.4 11M5.2 11C5.2 16.4 11 19.6 16 16.5M12 18L12 21.5M3 3L21 21',
      role: prism_icons.GlyphRole.line,
    ),
  ]);
  static const speaker = prism_icons.Glyph([
    prism_icons.GlyphPath('M3 9L7 9L12 4.5L12 19.5L7 15L3 15Z'),
    prism_icons.GlyphPath(
      'M15.5 8.5C17.5 10.4 17.5 13.6 15.5 15.5M18.5 5.5C22 9.3 22 14.7 18.5 18.5',
      role: prism_icons.GlyphRole.line,
    ),
  ]);
  static const hangup = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M2.6 15.8C1.3 13.5 2 11.2 4.2 10C8.5 7.4 15.5 7.4 19.8 10C22 11.2 22.7 13.5 21.4 15.8L16.8 14.8L16.2 12.8C13.5 12.1 10.5 12.1 7.8 12.8L7.2 14.8Z',
    ),
  ]);

  static const prism_icons.Glyph handset = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M6.6 3.9C5.5 3.6 4.2 4.4 3.8 5.6C2.6 10.6 13.4 21.4 18.4 20.2'
      'C19.6 19.8 20.4 18.5 20.1 17.4L17.1 14.9C16.3 14.3 15.3 14.5 14.6 15.2'
      'L13.5 16.3C10.9 14.9 9.1 13.1 7.7 10.5L8.8 9.4'
      'C9.5 8.7 9.7 7.7 9.1 6.9Z',
    ),
  ]);

  static const prism_icons.Glyph album = prism_icons.Glyph([
    prism_icons.GlyphBox(3.4, 4.4, 20.6, 19.6, 3.2),
    prism_icons.GlyphCircle(
      15.5,
      9.1,
      1.3,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
    prism_icons.GlyphPath(
      'M4.5 17.6L9.4 12.6C9.9 12.1 10.7 12.1 11.2 12.6L14.2 15.6'
      'L16.2 13.8C16.7 13.3 17.4 13.4 17.9 13.9L19.8 16.2',
      role: prism_icons.GlyphRole.detail,
    ),
  ]);

  static const prism_icons.Glyph selectTiles = prism_icons.Glyph([
    prism_icons.GlyphBox(3.5, 3.5, 10.2, 10.2, 2),
    prism_icons.GlyphBox(13.8, 3.5, 20.5, 10.2, 2),
    prism_icons.GlyphBox(3.5, 13.8, 10.2, 20.5, 2),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(13.8, 17.6),
      prism_icons.GlyphVertex(16.2, 20.0, 0.3),
      prism_icons.GlyphVertex(20.6, 14.8),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph photo = album;

  static const prism_icons.Glyph menuBars = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4.5, 8.8),
      prism_icons.GlyphVertex(19.5, 8.8),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4.5, 15.2),
      prism_icons.GlyphVertex(15.2, 15.2),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph newChat = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M13.2 4.5H7.2C5.4 4.5 4.2 5.7 4.2 7.5V16.8'
      'C4.2 18.6 5.4 19.8 7.2 19.8H16.5C18.3 19.8 19.5 18.6 19.5 16.8V11.2',
      role: prism_icons.GlyphRole.line,
    ),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(11.4, 12.6),
      prism_icons.GlyphVertex(19.6, 4.4),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph customize = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4, 8),
      prism_icons.GlyphVertex(12.2, 8),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(18.2, 8),
      prism_icons.GlyphVertex(20, 8),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphCircle(15.2, 8, 2.5),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4, 16),
      prism_icons.GlyphVertex(5.8, 16),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(11.8, 16),
      prism_icons.GlyphVertex(20, 16),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphCircle(8.8, 16, 2.5),
  ]);

  static const prism_icons.Glyph settingsGear = prism_icons.Glyph([
    prism_icons.GlyphCircle(12, 12, 3.15, role: prism_icons.GlyphRole.detail),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(9.86, 5.6, 0.9),
      prism_icons.GlyphVertex(10.35, 3.1, 1.05),
      prism_icons.GlyphVertex(13.65, 3.1, 1.05),
      prism_icons.GlyphVertex(14.14, 5.6, 0.9),
      prism_icons.GlyphVertex(16.47, 6.94, 0.9),
      prism_icons.GlyphVertex(18.88, 6.12, 1.05),
      prism_icons.GlyphVertex(20.53, 8.98, 1.05),
      prism_icons.GlyphVertex(18.61, 10.65, 0.9),
      prism_icons.GlyphVertex(18.61, 13.35, 0.9),
      prism_icons.GlyphVertex(20.53, 15.02, 1.05),
      prism_icons.GlyphVertex(18.88, 17.88, 1.05),
      prism_icons.GlyphVertex(16.47, 17.06, 0.9),
      prism_icons.GlyphVertex(14.14, 18.4, 0.9),
      prism_icons.GlyphVertex(13.65, 20.9, 1.05),
      prism_icons.GlyphVertex(10.35, 20.9, 1.05),
      prism_icons.GlyphVertex(9.86, 18.4, 0.9),
      prism_icons.GlyphVertex(7.53, 17.06, 0.9),
      prism_icons.GlyphVertex(5.12, 17.88, 1.05),
      prism_icons.GlyphVertex(3.47, 15.02, 1.05),
      prism_icons.GlyphVertex(5.39, 13.35, 0.9),
      prism_icons.GlyphVertex(5.39, 10.65, 0.9),
      prism_icons.GlyphVertex(3.47, 8.98, 1.05),
      prism_icons.GlyphVertex(5.12, 6.12, 1.05),
      prism_icons.GlyphVertex(7.53, 6.94, 0.9),
    ], closed: true),
  ]);

  static const prism_icons.Glyph backArrow = prism_icons.Glyphs.arrowBack;
  static const prism_icons.Glyph chevronRight =
      prism_icons.Glyphs.chevronForward;

  static const prism_icons.Glyph globeLink = prism_icons.Glyph([
    prism_icons.GlyphCircle(12, 12, 8.5),
    prism_icons.GlyphOval(
      8.4,
      3.6,
      15.6,
      20.4,
      role: prism_icons.GlyphRole.detail,
    ),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(3.8, 12),
      prism_icons.GlyphVertex(20.2, 12),
    ], role: prism_icons.GlyphRole.detail),
  ]);

  static const prism_icons.Glyph key = prism_icons.Glyph([
    prism_icons.GlyphCircle(8.4, 15.2, 4.1),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(11.4, 12.2),
      prism_icons.GlyphVertex(19.6, 4.4),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(16.6, 7.2),
      prism_icons.GlyphVertex(19.2, 9.6),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(14.2, 9.5),
      prism_icons.GlyphVertex(16.2, 11.4),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph protocol = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(8.8, 7.2),
      prism_icons.GlyphVertex(4.2, 12, 0.4),
      prism_icons.GlyphVertex(8.8, 16.8),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(15.2, 7.2),
      prism_icons.GlyphVertex(19.8, 12, 0.4),
      prism_icons.GlyphVertex(15.2, 16.8),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(13.4, 5.6),
      prism_icons.GlyphVertex(10.6, 18.4),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph catalog = prism_icons.Glyph([
    prism_icons.GlyphBox(3.8, 4.2, 20.2, 10.0, 2.2),
    prism_icons.GlyphBox(3.8, 14.0, 20.2, 19.8, 2.2),
  ]);

  static const prism_icons.Glyph refresh = prism_icons.Glyph([
    prism_icons.GlyphArc(
      12,
      12,
      7.6,
      math.pi * 0.18,
      math.pi * 1.57,
      role: prism_icons.GlyphRole.line,
    ),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(17.6, 3.6),
      prism_icons.GlyphVertex(17.6, 6.9, 0.3),
      prism_icons.GlyphVertex(14.3, 6.9),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph sparkleStar = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M12 3.3C12.7 8.4 15.6 11.3 20.7 12C15.6 12.7 12.7 15.6 12 20.7'
      'C11.3 15.6 8.4 12.7 3.3 12C8.4 11.3 11.3 8.4 12 3.3Z',
    ),
  ]);

  static const prism_icons.Glyph heart = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M12 20.2C11.6 20.2 11.2 20.0 10.9 19.7L5.1 14.1'
      'C3.1 12.2 3.0 8.9 4.9 6.9C6.8 4.9 9.9 4.9 11.8 6.9L12 7.1L12.2 6.9'
      'C14.1 4.9 17.2 4.9 19.1 6.9C21.0 8.9 20.9 12.2 18.9 14.1L13.1 19.7'
      'C12.8 20.0 12.4 20.2 12 20.2Z',
    ),
  ]);

  static const prism_icons.Glyph pulseBolt = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(13.4, 3.6, 0.8),
      prism_icons.GlyphVertex(5.8, 13.0, 0.8),
      prism_icons.GlyphVertex(11.6, 13.0, 0.4),
      prism_icons.GlyphVertex(10.6, 20.4, 0.8),
      prism_icons.GlyphVertex(18.2, 11.0, 0.8),
      prism_icons.GlyphVertex(12.4, 11.0, 0.4),
    ], closed: true),
  ]);

  static const prism_icons.Glyph eye = prism_icons.Glyphs.eye;
  static const prism_icons.Glyph eyeOff = prism_icons.Glyphs.eyeOff;
  static const prism_icons.Glyph check = prism_icons.Glyphs.check;

  static const prism_icons.Glyph shield = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M12 3.4L19.2 6.2V11.6C19.2 16.0 16.2 19.2 12 20.7'
      'C7.8 19.2 4.8 16.0 4.8 11.6V6.2Z',
    ),
  ]);

  static const prism_icons.Glyph trash = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4.5, 6.8),
      prism_icons.GlyphVertex(19.5, 6.8),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(9.2, 6.8),
      prism_icons.GlyphVertex(9.7, 4.3, 0.8),
      prism_icons.GlyphVertex(14.3, 4.3, 0.8),
      prism_icons.GlyphVertex(14.8, 6.8),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(6.6, 6.8),
      prism_icons.GlyphVertex(7.4, 19.8, 2.0),
      prism_icons.GlyphVertex(16.6, 19.8, 2.0),
      prism_icons.GlyphVertex(17.4, 6.8),
    ], closed: true),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(10.2, 10.6),
      prism_icons.GlyphVertex(10.2, 16.2),
    ], role: prism_icons.GlyphRole.detail),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(13.8, 10.6),
      prism_icons.GlyphVertex(13.8, 16.2),
    ], role: prism_icons.GlyphRole.detail),
  ]);

  static const prism_icons.Glyph info = prism_icons.Glyph([
    prism_icons.GlyphCircle(12, 12, 8.6),
    prism_icons.GlyphCircle(
      12,
      8.1,
      0.95,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(12, 11.2),
      prism_icons.GlyphVertex(12, 16.4),
    ], role: prism_icons.GlyphRole.detail),
  ]);

  static const prism_icons.Glyph persona = prism_icons.Glyph([
    prism_icons.GlyphBox(3.6, 4.2, 20.4, 19.8, 3.4),
    prism_icons.GlyphCircle(12, 9.7, 2.5, role: prism_icons.GlyphRole.detail),
    prism_icons.GlyphPath(
      'M7.4 16.8C8.3 14.9 10.0 14.0 12 14.0C14.0 14.0 15.7 14.9 16.6 16.8',
      role: prism_icons.GlyphRole.detail,
    ),
  ]);

  /// Theme palette icon aligned to the 24×24 grid with balanced 1.8 stroke.
  static const prism_icons.Glyph appearance = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M12 3.5C7.3 3.5 3.5 7.2 3.5 11.9C3.5 16.7 7.3 20.4 12.1 20.4'
      'C13.7 20.4 14.7 19.4 14.7 18.1C14.7 17.5 14.5 17.0 14.2 16.6'
      'C13.9 16.1 14.2 15.4 14.9 15.4H16.6C18.9 15.4 20.5 13.8 20.5 11.6'
      'C20.5 7.0 16.7 3.5 12 3.5Z',
    ),
    prism_icons.GlyphCircle(
      8.2,
      10.6,
      1.1,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
    prism_icons.GlyphCircle(
      11.6,
      7.7,
      1.1,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
    prism_icons.GlyphCircle(
      15.6,
      9.2,
      1.1,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
  ]);

  static const prism_icons.Glyph bubble = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M4.2 11.3C4.2 7.1 7.7 4.0 12.1 4.0C16.5 4.0 20.0 7.1 20.0 11.3'
      'C20.0 15.5 16.5 18.6 12.1 18.6C10.8 18.6 9.5 18.3 8.4 17.8'
      'L4.8 19.6L5.8 16.0C4.8 14.7 4.2 13.1 4.2 11.3Z',
    ),
  ]);

  static const prism_icons.Glyph context = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(12, 4.2, 1.0),
      prism_icons.GlyphVertex(20.2, 8.6, 1.0),
      prism_icons.GlyphVertex(12, 13.0, 1.0),
      prism_icons.GlyphVertex(3.8, 8.6, 1.0),
    ], closed: true),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4.5, 13.2),
      prism_icons.GlyphVertex(12, 17.2, 0.8),
      prism_icons.GlyphVertex(19.5, 13.2),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4.5, 16.8),
      prism_icons.GlyphVertex(12, 20.6, 0.8),
      prism_icons.GlyphVertex(19.5, 16.8),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph thinking = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M8.6 15.4C7.0 14.3 6.0 12.5 6.0 10.4C6.0 7.1 8.7 4.4 12.0 4.4'
      'C15.3 4.4 18.0 7.1 18.0 10.4C18.0 12.5 17.0 14.3 15.4 15.4'
      'C14.7 15.9 14.3 16.7 14.3 17.5H9.7C9.7 16.7 9.3 15.9 8.6 15.4Z',
    ),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(9.8, 20.2),
      prism_icons.GlyphVertex(14.2, 20.2),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph pin = prism_icons.Glyphs.pin;

  static const prism_icons.Glyph rename = prism_icons.Glyph([
    prism_icons.GlyphPath('M15.4 4.8L19.2 8.6L9.0 18.8L4.4 19.6L5.2 15.0Z'),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(13.2, 7.0),
      prism_icons.GlyphVertex(17.0, 10.8),
    ], role: prism_icons.GlyphRole.detail),
  ]);

  static const prism_icons.Glyph unarchive = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4, 10),
      prism_icons.GlyphVertex(4, 20, 2),
      prism_icons.GlyphVertex(20, 20, 2),
      prism_icons.GlyphVertex(20, 10),
    ]),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(8, 8),
      prism_icons.GlyphVertex(12, 4),
      prism_icons.GlyphVertex(16, 8),
    ]),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(12, 4),
      prism_icons.GlyphVertex(12, 15),
    ]),
  ]);

  static const prism_icons.Glyph archive = prism_icons.Glyph([
    prism_icons.GlyphBox(3.5, 4.2, 20.5, 8.6, 1.8),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(5.0, 8.6),
      prism_icons.GlyphVertex(5.0, 19.6, 2.2),
      prism_icons.GlyphVertex(19.0, 19.6, 2.2),
      prism_icons.GlyphVertex(19.0, 8.6),
    ], closed: true),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(9.6, 13.4),
      prism_icons.GlyphVertex(14.4, 13.4),
    ], role: prism_icons.GlyphRole.detail),
  ]);

  static const prism_icons.Glyph memory = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M6.0 5.4C6.0 4.3 6.9 3.6 8.0 3.6H16.0C17.1 3.6 18.0 4.3 18.0 5.4'
      'V20.2L12.0 16.6L6.0 20.2Z',
    ),
    prism_icons.GlyphCircle(12.0, 9.6, 1.8, role: prism_icons.GlyphRole.detail),
  ]);

  static const prism_icons.Glyph chatTab = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M4.0 11.4C4.0 7.1 7.6 4.0 12.1 4.0C16.6 4.0 20.2 7.1 20.2 11.4'
      'C20.2 15.7 16.6 18.8 12.1 18.8C10.8 18.8 9.5 18.5 8.4 18.0'
      'L4.6 19.8L5.6 16.2C4.6 14.9 4.0 13.2 4.0 11.4Z',
    ),
    prism_icons.GlyphCircle(
      9.5,
      11.4,
      1.05,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
    prism_icons.GlyphCircle(
      14.7,
      11.4,
      1.05,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
  ]);

  /// Five-petal sakura blossom for the middle tab — outline when
  /// idle, solid blossom with cut-out center pistil when active.
  static const prism_icons.Glyph sakura = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M9.88 9.09 C7.53 5.85 7.89 2.77 10.23 2.87 L12.0 4.45 L13.77 2.87 '
      'C16.11 2.77 16.47 5.85 14.12 9.09 C16.47 5.85 19.51 5.24 20.13 7.49 '
      'L19.18 9.67 L21.23 10.87 C22.04 13.06 19.23 14.35 15.42 13.11 '
      'C19.23 14.35 20.75 17.05 18.8 18.34 L16.44 18.11 L15.93 20.43 '
      'C14.1 21.88 12.0 19.6 12.0 15.6 C12.0 19.6 9.9 21.88 8.07 20.43 '
      'L7.56 18.11 L5.2 18.34 C3.25 17.05 4.77 14.35 8.58 13.11 '
      'C4.77 14.35 1.96 13.06 2.77 10.87 L4.82 9.67 L3.87 7.49 '
      'C4.49 5.24 7.53 5.85 9.88 9.09 Z',
    ),
    prism_icons.GlyphCircle(12, 12, 1.95, role: prism_icons.GlyphRole.detail),
  ]);

  static const prism_icons.Glyph momentsTab = sakura;

  static const prism_icons.Glyph meTab = prism_icons.Glyph([
    prism_icons.GlyphCircle(12, 8.2, 3.8),
    prism_icons.GlyphPath(
      'M4.8 19.6C5.4 16.2 8.2 14.2 12 14.2C15.8 14.2 18.6 16.2 19.2 19.6Z',
    ),
  ]);

  static const prism_icons.Glyph camera = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M4.2 8.0C4.2 6.8 5.1 6.0 6.3 6.0H8.2L9.4 4.2H14.6L15.8 6.0H17.7'
      'C18.9 6.0 19.8 6.8 19.8 8.0V17.4C19.8 18.6 18.9 19.5 17.7 19.5H6.3'
      'C5.1 19.5 4.2 18.6 4.2 17.4Z',
    ),
    prism_icons.GlyphCircle(12, 12.7, 3.3, role: prism_icons.GlyphRole.detail),
  ]);

  static const prism_icons.Glyph addPerson = prism_icons.Glyph([
    prism_icons.GlyphCircle(9.8, 8.2, 3.4),
    prism_icons.GlyphPath(
      'M3.8 19.4C4.4 16.2 6.8 14.2 9.8 14.2C12.8 14.2 15.2 16.2 15.8 19.4',
      role: prism_icons.GlyphRole.line,
    ),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(18, 9.6),
      prism_icons.GlyphVertex(18, 15.2),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(15.2, 12.4),
      prism_icons.GlyphVertex(20.8, 12.4),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph groupChat = everyone;
  static const prism_icons.Glyph copy = prism_icons.Glyphs.copy;

  static const prism_icons.Glyph download = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(12, 4.4),
      prism_icons.GlyphVertex(12, 15.2),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(7.6, 11.0),
      prism_icons.GlyphVertex(12, 15.4, 0.4),
      prism_icons.GlyphVertex(16.4, 11.0),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4.8, 18.8),
      prism_icons.GlyphVertex(19.2, 18.8),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph systemUpdate = prism_icons.Glyph([
    prism_icons.GlyphCircle(12, 12, 8.5),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(12, 7.6),
      prism_icons.GlyphVertex(12, 15.6),
    ], role: prism_icons.GlyphRole.detail),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(8.8, 12.6),
      prism_icons.GlyphVertex(12, 15.8, 0.3),
      prism_icons.GlyphVertex(15.2, 12.6),
    ], role: prism_icons.GlyphRole.detail),
  ]);

  static const prism_icons.Glyph receipt = prism_icons.Glyph([
    prism_icons.GlyphBox(4.8, 3.6, 19.2, 20.4, 2.8),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(8.4, 8.6),
      prism_icons.GlyphVertex(15.6, 8.6),
    ], role: prism_icons.GlyphRole.detail),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(8.4, 12.0),
      prism_icons.GlyphVertex(15.6, 12.0),
    ], role: prism_icons.GlyphRole.detail),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(8.4, 15.4),
      prism_icons.GlyphVertex(13.0, 15.4),
    ], role: prism_icons.GlyphRole.detail),
  ]);

  static const prism_icons.Glyph tag = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4.0, 4.0, 2.0),
      prism_icons.GlyphVertex(11.6, 4.0, 1.4),
      prism_icons.GlyphVertex(20.0, 12.4, 2.0),
      prism_icons.GlyphVertex(12.4, 20.0, 2.0),
      prism_icons.GlyphVertex(4.0, 11.6, 1.4),
    ], closed: true),
    prism_icons.GlyphCircle(
      8.5,
      8.5,
      1.2,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
  ]);

  static const prism_icons.Glyph filter = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(4.0, 5.4, 1.0),
      prism_icons.GlyphVertex(20.0, 5.4, 1.0),
      prism_icons.GlyphVertex(13.8, 12.6, 0.8),
      prism_icons.GlyphVertex(13.8, 18.8, 0.8),
      prism_icons.GlyphVertex(10.2, 17.2, 0.8),
      prism_icons.GlyphVertex(10.2, 12.6, 0.8),
    ], closed: true),
  ]);

  static const prism_icons.Glyph warning = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(12.0, 3.8, 1.8),
      prism_icons.GlyphVertex(20.5, 19.2, 1.8),
      prism_icons.GlyphVertex(3.5, 19.2, 1.8),
    ], closed: true),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(12.0, 9.5),
      prism_icons.GlyphVertex(12.0, 13.6),
    ], role: prism_icons.GlyphRole.detail),
    prism_icons.GlyphCircle(
      12.0,
      16.4,
      0.95,
      role: prism_icons.GlyphRole.detail,
      solid: true,
    ),
  ]);

  static const prism_icons.Glyph dot = prism_icons.Glyph([
    prism_icons.GlyphCircle(
      12,
      12,
      7.5,
      role: prism_icons.GlyphRole.line,
      solid: true,
    ),
  ]);

  static const prism_icons.Glyph close = prism_icons.Glyphs.close;

  static const prism_icons.Glyph reply = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(9.4, 6.4),
      prism_icons.GlyphVertex(4.4, 11.4, 0.4),
      prism_icons.GlyphVertex(9.4, 16.4),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPath(
      'M4.8 11.4H14.2C17.4 11.4 19.6 13.6 19.6 16.8V18.4',
      role: prism_icons.GlyphRole.line,
    ),
  ]);

  static const prism_icons.Glyph more = prism_icons.Glyph([
    prism_icons.GlyphCircle(
      5.5,
      12,
      1.6,
      role: prism_icons.GlyphRole.line,
      solid: true,
    ),
    prism_icons.GlyphCircle(
      12,
      12,
      1.6,
      role: prism_icons.GlyphRole.line,
      solid: true,
    ),
    prism_icons.GlyphCircle(
      18.5,
      12,
      1.6,
      role: prism_icons.GlyphRole.line,
      solid: true,
    ),
  ]);

  static const prism_icons.Glyph expandCollapsed =
      prism_icons.Glyphs.chevronDown;

  static const prism_icons.Glyph expandOpen = prism_icons.Glyph([
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(5.5, 15.25),
      prism_icons.GlyphVertex(12, 8.75, 0.4),
      prism_icons.GlyphVertex(18.5, 15.25),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph proactive = prism_icons.Glyph([
    prism_icons.GlyphCircle(12, 12, 8.5),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(12, 7.6),
      prism_icons.GlyphVertex(12, 12.2, 0.4),
      prism_icons.GlyphVertex(15.2, 14.2),
    ], role: prism_icons.GlyphRole.detail),
  ]);

  static const prism_icons.Glyph scene = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M12 3.8C7.5 3.8 3.8 7.5 3.8 12C3.8 16.5 7.5 20.2 12 20.2'
      'C16.5 20.2 20.2 16.5 20.2 12C20.2 7.5 16.5 3.8 12 3.8Z',
    ),
    prism_icons.GlyphPolyline(
      [
        prism_icons.GlyphVertex(12, 7.4),
        prism_icons.GlyphVertex(15.0, 12.0, 0.5),
        prism_icons.GlyphVertex(12, 16.6),
        prism_icons.GlyphVertex(9.0, 12.0, 0.5),
      ],
      closed: true,
      role: prism_icons.GlyphRole.detail,
    ),
  ]);

  static const prism_icons.Glyph bell = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M12 4.0C8.8 4.0 6.5 6.4 6.5 9.6V13.4L4.8 16.2H19.2L17.5 13.4'
      'V9.6C17.5 6.4 15.2 4.0 12 4.0Z',
    ),
    prism_icons.GlyphArc(
      12,
      17.4,
      2.3,
      0.15,
      math.pi - 0.3,
      role: prism_icons.GlyphRole.line,
    ),
  ]);

  static const prism_icons.Glyph battery = prism_icons.Glyph([
    prism_icons.GlyphBox(3.4, 7.0, 18.6, 17.0, 2.4),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(20.8, 10.2),
      prism_icons.GlyphVertex(20.8, 13.8),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(11.6, 9.4),
      prism_icons.GlyphVertex(9.4, 12.2, 0.3),
      prism_icons.GlyphVertex(12.6, 12.2, 0.3),
      prism_icons.GlyphVertex(10.4, 14.8),
    ], role: prism_icons.GlyphRole.detail),
  ]);

  static const prism_icons.Glyph sun = prism_icons.Glyph([
    prism_icons.GlyphCircle(12, 12, 4.1),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(12, 3.2),
      prism_icons.GlyphVertex(12, 5.2),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(12, 18.8),
      prism_icons.GlyphVertex(12, 20.8),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(3.2, 12),
      prism_icons.GlyphVertex(5.2, 12),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(18.8, 12),
      prism_icons.GlyphVertex(20.8, 12),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(5.8, 5.8),
      prism_icons.GlyphVertex(7.2, 7.2),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(16.8, 16.8),
      prism_icons.GlyphVertex(18.2, 18.2),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(18.2, 5.8),
      prism_icons.GlyphVertex(16.8, 7.2),
    ], role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPolyline([
      prism_icons.GlyphVertex(7.2, 16.8),
      prism_icons.GlyphVertex(5.8, 18.2),
    ], role: prism_icons.GlyphRole.line),
  ]);

  static const prism_icons.Glyph moon = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M19.4 14.3A7.8 7.8 0 1 1 9.7 4.6A6.1 6.1 0 0 0 19.4 14.3Z',
    ),
  ]);

  static const prism_icons.Glyph autoTheme = prism_icons.Glyph([
    prism_icons.GlyphCircle(12, 12, 8.5, role: prism_icons.GlyphRole.line),
    prism_icons.GlyphPath('M12 3.5A8.5 8.5 0 0 1 12 20.5Z', solid: true),
  ]);

  static const prism_icons.Glyph droplet = prism_icons.Glyph([
    prism_icons.GlyphPath(
      'M12 3.5C12 3.5 5.6 10.6 5.6 14.6C5.6 18.1 8.5 20.6 12 20.6'
      'C15.5 20.6 18.4 18.1 18.4 14.6C18.4 10.6 12 3.5 12 3.5Z',
    ),
  ]);
}

/// Vector glyphs and the wordmark used across Luna, backed by `prism_ui`'s
/// unified 24×24 stroke [prism_icons.Glyph] engine.
class LunaGlyph extends StatelessWidget {
  const LunaGlyph._({
    super.key,
    required this.size,
    required this.color,
    this.glyph,
    this.filled = false,
    this.fill,
    bool isWordmark = false,
  }) : _wordmark = isWordmark;

  const LunaGlyph.fromGlyph(
    prism_icons.Glyph glyph, {
    Key? key,
    double size = 20.0,
    Color? color,
    bool filled = false,
    double? fill,
  }) : this._(
         key: key,
         glyph: glyph,
         size: size,
         color: color,
         filled: filled,
         fill: fill,
       );

  const LunaGlyph.plus({
    Key? key,
    double size = 21.0,
    Color? color,
    double? fill,
  }) : this._(
         glyph: LunaGlyphs.plus,
         size: size,
         color: color,
         fill: fill,
         key: key,
       );

  const LunaGlyph.minus({Key? key, double size = 21.0, Color? color})
    : this._(glyph: LunaGlyphs.minus, size: size, color: color, key: key);

  const LunaGlyph.everyone({Key? key, double size = 22, Color? color})
    : this._(glyph: LunaGlyphs.everyone, size: size, color: color, key: key);

  const LunaGlyph.upArrow({
    Key? key,
    double size = 21.0,
    Color? color,
    double? fill,
  }) : this._(
         glyph: LunaGlyphs.upArrow,
         size: size,
         color: color,
         fill: fill,
         key: key,
       );

  const LunaGlyph.downArrow({Key? key, double size = 21.0, Color? color})
    : this._(glyph: LunaGlyphs.downArrow, size: size, color: color, key: key);

  const LunaGlyph.search({Key? key, double size = 20, Color? color})
    : this._(glyph: LunaGlyphs.search, size: size, color: color, key: key);

  const LunaGlyph.voiceWave({Key? key, double size = 22.0, Color? color})
    : this._(glyph: LunaGlyphs.voiceWave, size: size, color: color, key: key);

  const LunaGlyph.sticker({Key? key, double size = 21.5, Color? color})
    : this._(glyph: LunaGlyphs.sticker, size: size, color: color, key: key);

  const LunaGlyph.keyboard({Key? key, double size = 21.5, Color? color})
    : this._(glyph: LunaGlyphs.keyboard, size: size, color: color, key: key);

  const LunaGlyph.handset({Key? key, double size = 22, Color? color})
    : this._(glyph: LunaGlyphs.handset, size: size, color: color, key: key);

  const LunaGlyph.album({Key? key, double size = 28, Color? color})
    : this._(glyph: LunaGlyphs.album, size: size, color: color, key: key);

  const LunaGlyph.selectTiles({Key? key, double size = 20, Color? color})
    : this._(glyph: LunaGlyphs.selectTiles, size: size, color: color, key: key);

  const LunaGlyph.photo({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.photo, size: size, color: color, key: key);

  const LunaGlyph.menuBars({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.menuBars, size: size, color: color, key: key);

  const LunaGlyph.newChat({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.newChat, size: size, color: color, key: key);

  const LunaGlyph.customize({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.customize, size: size, color: color, key: key);

  const LunaGlyph.settingsGear({Key? key, double size = 22.0, Color? color})
    : this._(
        glyph: LunaGlyphs.settingsGear,
        size: size,
        color: color,
        key: key,
      );

  const LunaGlyph.wordmark({Key? key, double height = 24.0, Color? color})
    : this._(size: height, color: color, isWordmark: true, key: key);

  const LunaGlyph.backArrow({Key? key, double size = 21.0, Color? color})
    : this._(glyph: LunaGlyphs.backArrow, size: size, color: color, key: key);

  const LunaGlyph.chevronRight({Key? key, double size = 16.0, Color? color})
    : this._(
        glyph: LunaGlyphs.chevronRight,
        size: size,
        color: color,
        key: key,
      );

  const LunaGlyph.globeLink({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.globeLink, size: size, color: color, key: key);

  const LunaGlyph.key({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.key, size: size, color: color, key: key);

  const LunaGlyph.protocol({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.protocol, size: size, color: color, key: key);

  const LunaGlyph.catalog({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.catalog, size: size, color: color, key: key);

  const LunaGlyph.refresh({Key? key, double size = 20.5, Color? color})
    : this._(glyph: LunaGlyphs.refresh, size: size, color: color, key: key);

  const LunaGlyph.sparkleStar({
    Key? key,
    double size = 20.0,
    Color? color,
    bool filled = false,
  }) : this._(
         glyph: LunaGlyphs.sparkleStar,
         filled: filled,
         size: size,
         color: color,
         key: key,
       );

  const LunaGlyph.heart({
    Key? key,
    double size = 20.0,
    Color? color,
    bool filled = false,
  }) : this._(
         glyph: LunaGlyphs.heart,
         filled: filled,
         size: size,
         color: color,
         key: key,
       );

  const LunaGlyph.pulseBolt({Key? key, double size = 19.0, Color? color})
    : this._(glyph: LunaGlyphs.pulseBolt, size: size, color: color, key: key);

  const LunaGlyph.eye({
    Key? key,
    double size = 19.0,
    Color? color,
    bool obscured = true,
  }) : this._(
         glyph: obscured ? LunaGlyphs.eyeOff : LunaGlyphs.eye,
         size: size,
         color: color,
         key: key,
       );

  const LunaGlyph.check({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.check, size: size, color: color, key: key);

  const LunaGlyph.shield({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.shield, size: size, color: color, key: key);

  const LunaGlyph.trash({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.trash, size: size, color: color, key: key);

  const LunaGlyph.info({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.info, size: size, color: color, key: key);

  const LunaGlyph.persona({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.persona, size: size, color: color, key: key);

  const LunaGlyph.appearance({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.appearance, size: size, color: color, key: key);

  const LunaGlyph.bubble({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.bubble, size: size, color: color, key: key);

  const LunaGlyph.context({Key? key, double size = 19.0, Color? color})
    : this._(glyph: LunaGlyphs.context, size: size, color: color, key: key);

  const LunaGlyph.thinking({Key? key, double size = 19.0, Color? color})
    : this._(glyph: LunaGlyphs.thinking, size: size, color: color, key: key);

  const LunaGlyph.pin({
    Key? key,
    double size = 18.0,
    Color? color,
    bool filled = false,
  }) : this._(
         glyph: LunaGlyphs.pin,
         filled: filled,
         size: size,
         color: color,
         key: key,
       );

  const LunaGlyph.rename({Key? key, double size = 18.0, Color? color})
    : this._(glyph: LunaGlyphs.rename, size: size, color: color, key: key);

  const LunaGlyph.unarchive({Key? key, double size = 18.0, Color? color})
    : this._(glyph: LunaGlyphs.unarchive, size: size, color: color, key: key);

  const LunaGlyph.archive({Key? key, double size = 18.0, Color? color})
    : this._(glyph: LunaGlyphs.archive, size: size, color: color, key: key);

  const LunaGlyph.memory({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.memory, size: size, color: color, key: key);

  const LunaGlyph.chatTab({
    Key? key,
    double size = 23.0,
    Color? color,
    bool filled = false,
    double? fill,
  }) : this._(
         glyph: LunaGlyphs.chatTab,
         filled: filled,
         fill: fill,
         size: size,
         color: color,
         key: key,
       );

  const LunaGlyph.momentsTab({
    Key? key,
    double size = 23.0,
    Color? color,
    bool filled = false,
    double? fill,
  }) : this._(
         glyph: LunaGlyphs.sakura,
         filled: filled,
         fill: fill,
         size: size,
         color: color,
         key: key,
       );

  const LunaGlyph.sakura({
    Key? key,
    double size = 23.0,
    Color? color,
    bool filled = false,
    double? fill,
  }) : this._(
         glyph: LunaGlyphs.sakura,
         filled: filled,
         fill: fill,
         size: size,
         color: color,
         key: key,
       );

  const LunaGlyph.meTab({
    Key? key,
    double size = 23.0,
    Color? color,
    bool filled = false,
    double? fill,
  }) : this._(
         glyph: LunaGlyphs.meTab,
         filled: filled,
         fill: fill,
         size: size,
         color: color,
         key: key,
       );

  const LunaGlyph.camera({Key? key, double size = 19.0, Color? color})
    : this._(glyph: LunaGlyphs.camera, size: size, color: color, key: key);

  const LunaGlyph.addPerson({Key? key, double size = 19.0, Color? color})
    : this._(glyph: LunaGlyphs.addPerson, size: size, color: color, key: key);

  const LunaGlyph.groupChat({Key? key, double size = 19.0, Color? color})
    : this._(glyph: LunaGlyphs.groupChat, size: size, color: color, key: key);

  const LunaGlyph.copy({Key? key, double size = 18.0, Color? color})
    : this._(glyph: LunaGlyphs.copy, size: size, color: color, key: key);

  const LunaGlyph.download({Key? key, double size = 19.0, Color? color})
    : this._(glyph: LunaGlyphs.download, size: size, color: color, key: key);

  const LunaGlyph.systemUpdate({Key? key, double size = 20.0, Color? color})
    : this._(
        glyph: LunaGlyphs.systemUpdate,
        size: size,
        color: color,
        key: key,
      );

  const LunaGlyph.receipt({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.receipt, size: size, color: color, key: key);

  const LunaGlyph.tag({Key? key, double size = 18.0, Color? color})
    : this._(glyph: LunaGlyphs.tag, size: size, color: color, key: key);

  const LunaGlyph.filter({Key? key, double size = 18.0, Color? color})
    : this._(glyph: LunaGlyphs.filter, size: size, color: color, key: key);

  const LunaGlyph.warning({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.warning, size: size, color: color, key: key);

  const LunaGlyph.dot({Key? key, double size = 7.0, Color? color})
    : this._(glyph: LunaGlyphs.dot, size: size, color: color, key: key);

  const LunaGlyph.close({Key? key, double size = 19.5, Color? color})
    : this._(glyph: LunaGlyphs.close, size: size, color: color, key: key);

  const LunaGlyph.reply({Key? key, double size = 19.0, Color? color})
    : this._(glyph: LunaGlyphs.reply, size: size, color: color, key: key);

  const LunaGlyph.more({Key? key, double size = 21.0, Color? color})
    : this._(glyph: LunaGlyphs.more, size: size, color: color, key: key);

  const LunaGlyph.expand({
    Key? key,
    double size = 24.0,
    Color? color,
    bool expanded = false,
  }) : this._(
         glyph: expanded ? LunaGlyphs.expandOpen : LunaGlyphs.expandCollapsed,
         size: size,
         color: color,
         key: key,
       );

  const LunaGlyph.proactive({Key? key, double size = 20.0, Color? color})
    : this._(glyph: LunaGlyphs.proactive, size: size, color: color, key: key);

  const LunaGlyph.scene({Key? key, double size = 19.0, Color? color})
    : this._(glyph: LunaGlyphs.scene, size: size, color: color, key: key);

  const LunaGlyph.bell({Key? key, double size = 19.0, Color? color})
    : this._(glyph: LunaGlyphs.bell, size: size, color: color, key: key);

  const LunaGlyph.battery({Key? key, double size = 19.0, Color? color})
    : this._(glyph: LunaGlyphs.battery, size: size, color: color, key: key);

  const LunaGlyph.moon({
    Key? key,
    double size = 19.0,
    Color? color,
    bool filled = false,
  }) : this._(
         glyph: LunaGlyphs.moon,
         filled: filled,
         size: size,
         color: color,
         key: key,
       );

  @visibleForTesting
  bool drawsSameGlyph(LunaGlyph other) =>
      _wordmark == other._wordmark && identical(glyph, other.glyph);

  final prism_icons.Glyph? glyph;
  final double size;
  final Color? color;
  final bool filled;
  final double? fill;
  final bool _wordmark;

  @override
  Widget build(BuildContext context) {
    final Color resolvedColor =
        color ?? LunaBackdropStyle.glassForegroundOf(context);
    if (_wordmark) {
      return Semantics(
        header: true,
        label: 'Luna',
        child: CustomPaint(
          size: Size(size * 3.15, size),
          painter: _WordmarkPainter(
            resolvedColor,
            dpr: MediaQuery.devicePixelRatioOf(context),
          ),
        ),
      );
    }
    return LunaSmoothGlyphIcon(
      glyph!,
      size: size,
      color: resolvedColor,
      fill: (fill ?? (filled ? 1.0 : 0.0)).clamp(0.0, 1.0),
    );
  }
}

/// Drop-in smooth replacement for [prism_icons.GlyphIcon] that uses a two-stage
/// `4× → 2× → 1×` cached supersampled alpha mask so vector strokes remain
/// razor-sharp and 16× anti-aliased even on Impeller OpenGLES devices without
/// hardware MSAA.
class LunaSmoothGlyphIcon extends StatelessWidget {
  const LunaSmoothGlyphIcon(
    this.glyph, {
    super.key,
    this.fill,
    this.size,
    this.color,
  });

  final prism_icons.Glyph glyph;
  final double? fill;
  final double? size;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final IconThemeData iconTheme = IconTheme.of(context);
    final Color resolvedColor = color ?? iconTheme.color!;
    final double opacity = iconTheme.opacity ?? 1.0;
    final double side = size ?? iconTheme.size ?? prism_icons.Glyph.size;
    final double resolvedFill = (fill ?? iconTheme.fill ?? 0.0).clamp(0.0, 1.0);
    final double dpr = MediaQuery.devicePixelRatioOf(context);
    final Widget icon = SizedBox.square(
      dimension: side,
      child: Center(
        child: CustomPaint(
          size: Size.square(side),
          painter: _SmoothGlyphPainter(
            glyph: glyph,
            fill: resolvedFill,
            color: resolvedColor.withValues(alpha: resolvedColor.a * opacity),
            dpr: dpr,
          ),
        ),
      ),
    );
    if (glyph.matchTextDirection &&
        Directionality.of(context) == TextDirection.rtl) {
      return Transform.flip(flipX: true, child: icon);
    }
    return icon;
  }
}

/// Smooth supersampled counterpart of [prism_icons.AnimatedGlyph], preserving
/// the exact 350ms fill curve and 10% pop bounce.
class LunaAnimatedGlyph extends StatefulWidget {
  const LunaAnimatedGlyph({
    super.key,
    required this.glyph,
    required this.filled,
  });

  final prism_icons.Glyph glyph;
  final bool filled;

  @override
  State<LunaAnimatedGlyph> createState() => _LunaAnimatedGlyphState();
}

class _LunaAnimatedGlyphState extends State<LunaAnimatedGlyph>
    with TickerProviderStateMixin {
  static const Duration _fillDuration = Duration(milliseconds: 350);
  static const double _popScale = 0.1;

  late final AnimationController _controller = AnimationController(
    vsync: this,
    duration: _fillDuration,
    value: widget.filled ? 1.0 : 0.0,
  );
  late final CurvedAnimation _fill = CurvedAnimation(
    parent: _controller,
    curve: Curves.easeInOutCubic,
  );
  late final AnimationController _pop = AnimationController(
    vsync: this,
    duration: _fillDuration,
  );
  late final Listenable _animation = Listenable.merge(<Listenable>[
    _fill,
    _pop,
  ]);

  @override
  void didUpdateWidget(covariant LunaAnimatedGlyph oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.filled == widget.filled) return;
    if (widget.filled) {
      _controller.forward();
      if (!_pop.isAnimating) {
        _pop.forward(from: 0.0);
      }
    } else {
      _controller.reverse();
    }
  }

  @override
  void dispose() {
    _fill.dispose();
    _controller.dispose();
    _pop.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: _animation,
      builder: (BuildContext context, _) {
        final double pop = _pop.isAnimating
            ? math.sin(math.pi * _pop.value) * _popScale
            : 0.0;
        return Transform.scale(
          scale: 1.0 + pop,
          child: LunaSmoothGlyphIcon(widget.glyph, fill: _fill.value),
        );
      },
    );
  }
}

typedef _GlyphMaskKey = (int, int, int);

/// Bounded LRU cache of `2×` pre-filtered (from `4×`) monochrome alpha masks.
/// Two cascaded `2×` bilinear downsamples yield exact 16× SSAA on every GPU.
class _LunaSupersampledMaskCache {
  static const int _maxStaticEntries = 160;
  static const int _maxAnimatedEntries = 48;
  static final LinkedHashMap<_GlyphMaskKey, ui.Image> _staticGlyphs =
      LinkedHashMap<_GlyphMaskKey, ui.Image>();
  static final LinkedHashMap<_GlyphMaskKey, ui.Image> _animatedGlyphs =
      LinkedHashMap<_GlyphMaskKey, ui.Image>();
  static final LinkedHashMap<(int, int), ui.Image> _wordmarks =
      LinkedHashMap<(int, int), ui.Image>();

  static ui.Image? glyphMask(
    prism_icons.Glyph glyph,
    double fill,
    int targetPx,
  ) {
    if (targetPx <= 0) return null;
    final int fillBucket = (fill.clamp(0.0, 1.0) * 16).round();
    final bool isStatic = fillBucket == 0 || fillBucket == 16;
    final LinkedHashMap<_GlyphMaskKey, ui.Image> cache = isStatic
        ? _staticGlyphs
        : _animatedGlyphs;
    final int maxEntries = isStatic ? _maxStaticEntries : _maxAnimatedEntries;
    final _GlyphMaskKey key = (identityHashCode(glyph), fillBucket, targetPx);
    final ui.Image? hit = cache.remove(key);
    if (hit != null) {
      cache[key] = hit;
      return hit;
    }
    final double quantizedFill = fillBucket / 16.0;
    final ui.Image mask = _bakeMask(
      widthPx: targetPx,
      heightPx: targetPx,
      drawWhite: (Canvas canvas, Size logicalSize) {
        prism_icons.GlyphPainter(
          glyph: glyph,
          fill: quantizedFill,
          color: Colors.white,
        ).paint(canvas, logicalSize);
      },
    );
    cache[key] = mask;
    if (cache.length > maxEntries) {
      final ui.Image evicted = cache.remove(cache.keys.first)!;
      _deferDispose(evicted);
    }
    return mask;
  }

  static ui.Image? wordmarkMask(int widthPx, int heightPx) {
    if (widthPx <= 0 || heightPx <= 0) return null;
    final (int, int) key = (widthPx, heightPx);
    final ui.Image? hit = _wordmarks.remove(key);
    if (hit != null) {
      _wordmarks[key] = hit;
      return hit;
    }
    final ui.Image mask = _bakeMask(
      widthPx: widthPx,
      heightPx: heightPx,
      drawWhite: (Canvas canvas, Size logicalSize) {
        _WordmarkPainter.paintVector(canvas, logicalSize, Colors.white);
      },
    );
    _wordmarks[key] = mask;
    if (_wordmarks.length > 8) {
      final ui.Image evicted = _wordmarks.remove(_wordmarks.keys.first)!;
      _deferDispose(evicted);
    }
    return mask;
  }

  static ui.Image _bakeMask({
    required int widthPx,
    required int heightPx,
    required void Function(Canvas canvas, Size size) drawWhite,
  }) {
    final int w2 = math.max(2, widthPx * 2);
    final int h2 = math.max(2, heightPx * 2);
    final int w4 = w2 * 2;
    final int h4 = h2 * 2;

    final ui.PictureRecorder rec4 = ui.PictureRecorder();
    final Canvas c4 = Canvas(rec4);
    drawWhite(c4, Size(w4.toDouble(), h4.toDouble()));
    final ui.Picture pic4 = rec4.endRecording();
    final ui.Image img4 = pic4.toImageSync(w4, h4);
    pic4.dispose();

    final ui.PictureRecorder rec2 = ui.PictureRecorder();
    final Canvas c2 = Canvas(rec2);
    c2.drawImageRect(
      img4,
      Rect.fromLTWH(0, 0, w4.toDouble(), h4.toDouble()),
      Rect.fromLTWH(0, 0, w2.toDouble(), h2.toDouble()),
      Paint()..filterQuality = FilterQuality.low,
    );
    final ui.Picture pic2 = rec2.endRecording();
    final ui.Image img2 = pic2.toImageSync(w2, h2);
    pic2.dispose();
    img4.dispose();
    return img2;
  }

  static void _deferDispose(ui.Image image) {
    SchedulerBinding.instance.addPostFrameCallback((_) => image.dispose());
  }
}

class _SmoothGlyphPainter extends CustomPainter {
  const _SmoothGlyphPainter({
    required this.glyph,
    required this.fill,
    required this.color,
    required this.dpr,
  });

  final prism_icons.Glyph glyph;
  final double fill;
  final Color color;
  final double dpr;

  @override
  void paint(Canvas canvas, Size size) {
    final double side = size.shortestSide;
    if (side <= 0) return;
    // Quantize to 4 px buckets so 20/20.5/21/22/22.5/23dp icons share masks.
    final int targetPx = (((side * dpr).ceil() + 3) & ~3).clamp(16, 256);
    final ui.Image? mask = _LunaSupersampledMaskCache.glyphMask(
      glyph,
      fill,
      targetPx,
    );
    if (mask == null) {
      prism_icons.GlyphPainter(
        glyph: glyph,
        fill: fill,
        color: color,
      ).paint(canvas, size);
      return;
    }
    canvas.drawImageRect(
      mask,
      Rect.fromLTWH(0, 0, mask.width.toDouble(), mask.height.toDouble()),
      Offset.zero & size,
      Paint()
        ..colorFilter = ColorFilter.mode(color, BlendMode.srcIn)
        ..filterQuality = FilterQuality.low,
    );
  }

  @override
  bool shouldRepaint(covariant _SmoothGlyphPainter oldDelegate) =>
      oldDelegate.glyph != glyph ||
      oldDelegate.fill != fill ||
      oldDelegate.color != color ||
      oldDelegate.dpr != dpr;
}

class _WordmarkPainter extends CustomPainter {
  const _WordmarkPainter(this.color, {required this.dpr});

  final Color color;
  final double dpr;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.isEmpty) return;
    final int widthPx = (size.width * dpr).ceil().clamp(32, 512);
    final int heightPx = (size.height * dpr).ceil().clamp(16, 256);
    final ui.Image? mask = _LunaSupersampledMaskCache.wordmarkMask(
      widthPx,
      heightPx,
    );
    if (mask == null) {
      paintVector(canvas, size, color);
      return;
    }
    canvas.drawImageRect(
      mask,
      Rect.fromLTWH(0, 0, mask.width.toDouble(), mask.height.toDouble()),
      Offset.zero & size,
      Paint()
        ..colorFilter = ColorFilter.mode(color, BlendMode.srcIn)
        ..filterQuality = FilterQuality.low,
    );
  }

  static void paintVector(Canvas canvas, Size size, Color color) {
    final double h = size.height;
    final double s = h / 24.0;
    final Paint stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = 3.75 * s
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round;

    final double base = 20.5 * s;
    final double xTop = 9.5 * s;
    final double capTop = 3.5 * s;

    final Path wordPath = Path()
      ..moveTo(3.2 * s, capTop)
      ..lineTo(3.2 * s, base - 3.0 * s)
      ..quadraticBezierTo(3.2 * s, base, 6.2 * s, base)
      ..lineTo(13.2 * s, base)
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

    final double aCenterX = 62.2 * s;
    final double aCenterY = (xTop + base) * 0.5;
    final double aRadius = 5.4 * s;
    canvas.drawOval(
      Rect.fromCenter(
        center: Offset(aCenterX, aCenterY),
        width: aRadius * 2.0,
        height: aRadius * 2.0,
      ),
      stroke,
    );
    canvas.drawLine(
      Offset(aCenterX + aRadius, xTop + 0.6 * s),
      Offset(aCenterX + aRadius, base),
      stroke,
    );
  }

  @override
  bool shouldRepaint(covariant _WordmarkPainter oldDelegate) =>
      oldDelegate.color != color || oldDelegate.dpr != dpr;
}
