// Opt-in host widget-tree timing harness (NOT a device/GPU frame benchmark).
// Run manually:
//   flutter test --no-pub tool/benchmark_flutter_ui_test.dart --reporter expanded

import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';

int _percentile(List<int> sorted, double p) {
  if (sorted.isEmpty) return 0;
  final index = ((sorted.length - 1) * p).round().clamp(0, sorted.length - 1);
  return sorted[index];
}

void main() {
  testWidgets('chat_feed_2k_build_append_scroll_and_ime', (tester) async {
    const int count = int.fromEnvironment('LUNA_UI_ROWS', defaultValue: 2000);
    final int baseMs = DateTime(2026, 12, 1, 9).millisecondsSinceEpoch;
    final List<LunaChatMessage> baseRows = List<LunaChatMessage>.generate(
      count,
      (int i) => LunaChatMessage(
        id: 'ui_m$i',
        sender: i.isEven ? LunaMessageSender.user : LunaMessageSender.ai,
        sentAtMs: baseMs + i * 180000,
        text: i % 11 == 0
            ? '😊✨'
            : i % 5 == 0
            ? '这是一条稍长一些的合成中文消息，用于测试长列表分组与排版缓存的第 $i 条内容。'
            : '消息 $i',
      ),
      growable: false,
    );

    final inputHeight = ValueNotifier<double>(56);
    final drawerHeight = ValueNotifier<double>(0);
    addTearDown(inputHeight.dispose);
    addTearDown(drawerHeight.dispose);

    Widget buildFeed(List<LunaChatMessage> rows) => MaterialApp(
      home: Scaffold(
        resizeToAvoidBottomInset: false,
        body: LunaChatFeed(
          conversationId: 'ui_bench_2k',
          messages: rows,
          inputBarHeightListenable: inputHeight,
          drawerHeightListenable: drawerHeight,
          suppressNextEntranceAnimation: true,
        ),
      ),
    );

    final initialSw = Stopwatch()..start();
    await tester.pumpWidget(buildFeed(baseRows));
    await tester.pump();
    initialSw.stop();

    final appendTimings = <int>[];
    var current = List<LunaChatMessage>.of(baseRows);
    for (var i = 0; i < 25; i++) {
      final next = LunaChatMessage(
        id: 'ui_tail_$i',
        sender: i.isEven ? LunaMessageSender.user : LunaMessageSender.ai,
        sentAtMs: baseMs + (count + i) * 180000,
        text: '追加消息 $i',
      );
      current = [...current, next];
      final sw = Stopwatch()..start();
      await tester.pumpWidget(buildFeed(current));
      await tester.pump();
      sw.stop();
      if (i >= 5) appendTimings.add(sw.elapsedMicroseconds);
    }
    appendTimings.sort();

    final scrollSw = Stopwatch()..start();
    final scrollView = find.byType(CustomScrollView);
    for (var i = 0; i < 20; i++) {
      await tester.drag(scrollView, const Offset(0, 320));
      await tester.pump();
    }
    scrollSw.stop();

    final imeTimings = <int>[];
    for (var i = 0; i < 35; i++) {
      inputHeight.value = 56 + (i % 10) * 6.0;
      final sw = Stopwatch()..start();
      await tester.pump(const Duration(milliseconds: 16));
      sw.stop();
      if (i >= 5) imeTimings.add(sw.elapsedMicroseconds);
    }
    imeTimings.sort();

    stdout.writeln(
      jsonEncode({
        'bench': 'chat_feed_2k_host',
        'rows': count,
        'initial_pump_us': initialSw.elapsedMicroseconds,
        'tail_append_median_us': _percentile(appendTimings, 0.5),
        'tail_append_p95_us': _percentile(appendTimings, 0.95),
        'scroll_20_steps_us': scrollSw.elapsedMicroseconds,
        'ime_tick_median_us': _percentile(imeTimings, 0.5),
        'ime_tick_p95_us': _percentile(imeTimings, 0.95),
      }),
    );
  });

  testWidgets('luna_surface_200_static_cards', (tester) async {
    Widget buildCards(int rev) => MaterialApp(
      home: LunaPageBackdrop(
        isChat: false,
        child: Scaffold(
          backgroundColor: Colors.transparent,
          body: SingleChildScrollView(
            child: Column(
              children: [
                for (var i = 0; i < 200; i++)
                  Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 12,
                      vertical: 4,
                    ),
                    child: LunaSurface(
                      padding: const EdgeInsets.all(12),
                      child: Text('Card $i rev $rev'),
                    ),
                  ),
              ],
            ),
          ),
        ),
      ),
    );

    final initialSw = Stopwatch()..start();
    await tester.pumpWidget(buildCards(0));
    await tester.pump();
    initialSw.stop();

    final rebuildTimings = <int>[];
    for (var i = 1; i <= 25; i++) {
      final sw = Stopwatch()..start();
      await tester.pumpWidget(buildCards(i));
      await tester.pump();
      sw.stop();
      if (i > 5) rebuildTimings.add(sw.elapsedMicroseconds);
    }
    rebuildTimings.sort();

    stdout.writeln(
      jsonEncode({
        'bench': 'luna_surface_200_static_host',
        'initial_pump_us': initialSw.elapsedMicroseconds,
        'rebuild_median_us': _percentile(rebuildTimings, 0.5),
        'rebuild_p95_us': _percentile(rebuildTimings, 0.95),
      }),
    );
  });

  testWidgets('luna_smooth_glyph_icon_cold_vs_warm', (tester) async {
    const glyphs = [
      LunaGlyphs.plus,
      LunaGlyphs.minus,
      LunaGlyphs.everyone,
      LunaGlyphs.upArrow,
      LunaGlyphs.downArrow,
      LunaGlyphs.search,
      LunaGlyphs.voiceWave,
      LunaGlyphs.sticker,
      LunaGlyphs.keyboard,
    ];

    Widget buildGrid(double sizeDelta) => MaterialApp(
      home: Scaffold(
        body: Wrap(
          children: [
            for (final baseSize in [18.0, 22.0, 24.0, 28.0])
              for (final glyph in glyphs)
                LunaSmoothGlyphIcon(
                  glyph,
                  size: baseSize + sizeDelta,
                  color: Colors.white,
                ),
          ],
        ),
      ),
    );

    final coldSw = Stopwatch()..start();
    await tester.pumpWidget(buildGrid(0));
    await tester.pump();
    coldSw.stop();

    final warmTimings = <int>[];
    for (var i = 0; i < 25; i++) {
      final sw = Stopwatch()..start();
      await tester.pumpWidget(buildGrid(0));
      await tester.pump();
      sw.stop();
      if (i >= 5) warmTimings.add(sw.elapsedMicroseconds);
    }
    warmTimings.sort();

    final jitterTimings = <int>[];
    for (var i = 0; i < 25; i++) {
      final delta = (i % 6) * 0.25;
      final sw = Stopwatch()..start();
      await tester.pumpWidget(buildGrid(delta));
      await tester.pump();
      sw.stop();
      if (i >= 5) jitterTimings.add(sw.elapsedMicroseconds);
    }
    jitterTimings.sort();

    stdout.writeln(
      jsonEncode({
        'bench': 'luna_smooth_glyph_host',
        'glyph_count': glyphs.length * 4,
        'cold_pump_us': coldSw.elapsedMicroseconds,
        'warm_median_us': _percentile(warmTimings, 0.5),
        'warm_p95_us': _percentile(warmTimings, 0.95),
        'jitter_median_us': _percentile(jitterTimings, 0.5),
        'jitter_p95_us': _percentile(jitterTimings, 0.95),
      }),
    );
  });
}
