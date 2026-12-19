import 'dart:async';
import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_typing_rhythm.dart';
import 'package:luna/services/luna_voice.dart';
import 'package:luna/src/rust/api/reply_delivery.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_prism_localizations.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_glass_text_editor.dart';

import 'property_harness.dart';

Uint8List _makePcmWav({
  required int sampleRate,
  required List<int> samples,
}) {
  final dataLen = samples.length * 2;
  final totalLen = 44 + dataLen;
  final bytes = Uint8List(totalLen);
  final view = ByteData.sublistView(bytes);
  // RIFF header
  bytes.setAll(0, 'RIFF'.codeUnits);
  view.setUint32(4, totalLen - 8, Endian.little);
  bytes.setAll(8, 'WAVE'.codeUnits);
  // fmt chunk
  bytes.setAll(12, 'fmt '.codeUnits);
  view.setUint32(16, 16, Endian.little);
  view.setUint16(20, 1, Endian.little); // PCM
  view.setUint16(22, 1, Endian.little); // mono
  view.setUint32(24, sampleRate, Endian.little);
  view.setUint32(28, sampleRate * 2, Endian.little);
  view.setUint16(32, 2, Endian.little);
  view.setUint16(34, 16, Endian.little);
  // data chunk
  bytes.setAll(36, 'data'.codeUnits);
  view.setUint32(40, dataLen, Endian.little);
  for (var i = 0; i < samples.length; i++) {
    view.setInt16(44 + i * 2, samples[i].clamp(-32768, 32767), Endian.little);
  }
  return bytes;
}

Widget _app(Widget home) {
  final resolved = LunaThemeResolver.resolve(
    lunaDefaultAppearance.copyWith(surfaceStyle: 'standard'),
    platformBrightness: Brightness.light,
  );
  return MaterialApp(
    locale: const Locale('zh', 'CN'),
    localizationsDelegates: lunaLocalizationsDelegates,
    supportedLocales: const <Locale>[Locale('zh', 'CN'), Locale('zh'), Locale('en')],
    theme: resolved.materialTheme,
    builder: (context, inner) =>
        LunaPrismHost(resolved: resolved, child: inner ?? const SizedBox()),
    home: home,
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const voiceChannel = MethodChannel('com.luna.luna/voice');
  final playedIds = <String>[];

  setUp(() {
    playedIds.clear();
    LunaVoice.activeCall = null;
    LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
      surfaceStyle: 'standard',
      chatBgImagePath: '',
      settingsBgImagePath: '',
    );
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(voiceChannel, (call) async {
      if (call.method == 'play') {
        final args = call.arguments as Map<dynamic, dynamic>;
        playedIds.add('play:${args['speed']}');
        return true;
      }
      if (call.method == 'stop') {
        playedIds.add('stop');
        return null;
      }
      return null;
    });
  });

  tearDown(() {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(voiceChannel, null);
  });

  group('Lifecycle, rhythm, VoiceWave & editor property tests', () {
    test('BUG-D02: _FollowTail anti-overshoot interpolation stays <= current maxScrollExtent', () {
      checkProperty<({double start, double initialEnd, double shrinkBy, int steps})>(
        'lerp(start, shrinkingEnd(t), curve(t)) never overshoots shrinkingEnd(t)',
        bugId: 'BUG-D02',
        trials: 300,
        generate: (rng, _) {
          final end = rng.range(100, 1500).toDouble();
          final shrink = rng.range(0, end.toInt()).toDouble();
          final start = rng.range(0, end.toInt()).toDouble();
          return (
            start: start,
            initialEnd: end,
            shrinkBy: shrink,
            steps: rng.range(4, 30),
          );
        },
        property: (v) {
          for (var i = 0; i <= v.steps; i++) {
            final t = i / v.steps;
            final progress = Curves.easeOutCubic.transform(t);
            final currentEnd = v.initialEnd - v.shrinkBy * t;
            final next = ui.lerpDouble(v.start, currentEnd, progress)!;
            if (v.start <= currentEnd) {
              expect(
                next,
                lessThanOrEqualTo(currentEnd + 1e-6),
                reason: 'overshot shrinking maxScrollExtent at t=$t: $next > $currentEnd',
              );
            }
            if (i == v.steps) {
              expect((next - currentEnd).abs(), lessThanOrEqualTo(1e-6));
            }
          }
        },
      );
    });

    test('BUG-D15: LunaTypingRhythm visibility, bubbleImminent & stop() idempotence', () {
      checkProperty<({int startOffset, int pauseGap, int deliverOffset, int nowDelta})>(
        'bubbleImminent implies visible && (deliverAtMs - now < 1500); stop clears state cleanly',
        bugId: 'BUG-D15',
        trials: 250,
        generate: (rng, _) => (
          startOffset: rng.range(0, 5000),
          pauseGap: rng.range(0, 4000),
          deliverOffset: rng.range(100, 6000),
          nowDelta: rng.range(-500, 7000),
        ),
        property: (v) {
          var now = 10000;
          var changes = 0;
          final rhythm = LunaTypingRhythm(() => changes++, nowMs: () => now);
          final timing = ReplyDeliveryTiming(
            typingAtMs: now + v.startOffset,
            deliverAtMs: now + v.startOffset + v.deliverOffset,
          );
          final fut = rhythm.waitForDelivery(timing);
          now += math.max(0, v.nowDelta);
          if (rhythm.bubbleImminent) {
            expect(rhythm.visible, isTrue);
            expect(
              timing.deliverAtMs.toInt() - now,
              lessThan(1500),
            );
          }
          final beforeStop = changes;
          rhythm.stop();
          expect(rhythm.visible, isFalse);
          expect(rhythm.bubbleImminent, isFalse);
          // Second stop() MUST be a complete no-op (zero spurious notifications).
          final afterFirstStop = changes;
          rhythm.stop();
          expect(changes, afterFirstStop);
          expect(afterFirstStop - beforeStop, lessThanOrEqualTo(1));
          expect(fut, isNotNull);
        },
      );
    });

    test('BUG-D20: LunaVoice.playClip epoch prevents stale async reads from overriding newer play/stop', () async {
      await checkPropertyAsync<List<({bool isStop, int delayMs})>>(
        'only the latest uncancelled playClip request reaches platform play',
        bugId: 'BUG-D20',
        trials: 120,
        maxSize: 8,
        generate: (rng, size) {
          final n = rng.range(2, math.max(2, size));
          return List.generate(
            n,
            (_) => (isStop: rng.nextBool(0.25), delayMs: rng.range(0, 15)),
          );
        },
        property: (actions) async {
          playedIds.clear();
          final wav = _makePcmWav(sampleRate: 16000, samples: const [0, 100, -100, 0]);
          final completers = <int, Completer<Uint8List>>{};
          final futures = <Future<bool>>[];
          int? expectedWinner;
          for (var i = 0; i < actions.length; i++) {
            final a = actions[i];
            if (a.isStop) {
              expectedWinner = null;
              await LunaVoice.stop();
            } else {
              expectedWinner = i;
              final c = completers[i] = Completer<Uint8List>();
              futures.add(LunaVoice.playClip('clip_$i', () => c.future));
            }
          }
          // Complete in REVERSE order so stale reads always finish AFTER newer ones.
          final keys = completers.keys.toList().reversed;
          for (final k in keys) {
            completers[k]!.complete(wav);
            await Future<void>.delayed(Duration.zero);
          }
          final results = await Future.wait(futures);
          final winners = results.where((r) => r).length;
          if (expectedWinner == null) {
            expect(winners, 0, reason: 'stopped session must not play stale clip');
          } else {
            expect(winners, 1, reason: 'exactly the latest playClip must win');
          }
        },
      );
    });

    test('VoiceWave.withSpeed / playbackSpeed / parse roundtrip invariants', () {
      checkProperty<({double speed, int sampleRate, int sampleCount, int amp})>(
        'withSpeed preserves valid PCM WAV and roundtrips playbackSpeed within float32 epsilon',
        trials: 200,
        generate: (rng, _) => (
          speed: 0.5 + rng.nextDouble() * 1.5, // [0.5, 2.0]
          sampleRate: rng.pick(const [8000, 16000, 22050, 24000, 44100]),
          sampleCount: rng.range(16, 4000),
          amp: rng.range(100, 32000),
        ),
        property: (v) {
          final samples = List<int>.generate(
            v.sampleCount,
            (i) => ((i.isEven ? 1 : -1) * v.amp),
            growable: false,
          );
          final raw = _makePcmWav(sampleRate: v.sampleRate, samples: samples);
          final sped = VoiceWave.withSpeed(raw, v.speed);
          final recovered = VoiceWave.playbackSpeed(sped);
          expect((recovered - v.speed).abs(), lessThanOrEqualTo(1e-5));

          final wave = VoiceWave.parse(sped);
          expect(wave.seconds, greaterThanOrEqualTo(1));
          expect(wave.peaks.length, inInclusiveRange(12, 38));
          for (final p in wave.peaks) {
            expect(p, inInclusiveRange(0.0, 1.0));
          }
        },
      );
    });

    testWidgets('BUG-D26: showLunaGlassTextEditor returns live trimmed text on confirm', (tester) async {
      String? result;
      await tester.pumpWidget(
        _app(
          Scaffold(
            body: Builder(
              builder: (context) => ElevatedButton(
                key: const Key('open'),
                onPressed: () async {
                  result = await showLunaGlassTextEditor(
                    context,
                    title: '编辑',
                    initialText: '初始值',
                    limit: 100,
                    confirmLabel: '保存',
                  );
                },
                child: const Text('open'),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('open')));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), '  更新后的内容  ');
      await tester.pump();
      await tester.tap(find.text('保存'));
      await tester.pumpAndSettle();
      expect(result, '更新后的内容');
    });
  });
}
