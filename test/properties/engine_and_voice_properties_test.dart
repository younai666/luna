import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/luna_chat_engine.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_voice.dart';
import 'package:luna/services/voice_socket.dart';
import 'package:luna/src/rust/api/chat_completion.dart';

import 'property_harness.dart';

/// Reference uncached full-scan specification for `LunaChatEngine.callWindow`.
({int start, List<ChatTurnInput> turns}) _referenceCallWindow(
  List<LunaChatMessage> source,
  String call, {
  int prefix = 0,
}) {
  final tail = <LunaChatMessage>[];
  var start = prefix;
  for (var i = source.length - 1; i >= 0; i--) {
    final m = source[i];
    if (m.replyDeferred || m.isCallRecord) continue;
    if (tail.length < 48) {
      tail.add(m);
    } else {
      start++;
    }
  }
  return (start: start, turns: LunaChatEngine.callTurns(tail.reversed, call));
}

List<String> _turnSummary(List<ChatTurnInput> turns) => [
  for (final t in turns) '${t.role}:${t.content}:${t.messageTimes?.length ?? 0}',
];

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const voiceChannel = MethodChannel('com.luna.luna/voice');
  final voiceCalls = <String>[];

  setUp(() {
    voiceCalls.clear();
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(voiceChannel, (call) async {
      voiceCalls.add(call.method);
      if (call.method == 'pcmDrain') return true;
      if (call.method == 'pcmStop') return 120;
      return null;
    });
  });

  tearDown(() {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(voiceChannel, null);
  });

  group('Engine, callWindow, UTF-8 & voice socket property tests', () {
    test('BUG-D23 / F-10: callTurns afterBytes matches utf8.encode(content).length including lone surrogates', () {
      checkProperty<List<({bool isUser, String text, int sentAtMs})>>(
        'callTurns messageTimes.afterBytes == utf8.encode(content).length',
        bugId: 'BUG-D23/F-10',
        trials: 300,
        maxSize: 20,
        generate: (rng, size) {
          final len = rng.range(1, size + 1);
          return List.generate(len, (i) {
            final roll = rng.nextDouble();
            final String text;
            if (roll < 0.2) {
              // Deliberately inject lone high/low surrogates & adjacent pairs!
              const units = <int>[
                0xD800,
                0xD83D,
                0xDBFF,
                0xDC00,
                0xDE00,
                0xDFFF,
                0x0041,
                0x00E9,
                0x4E2D,
              ];
              final n = rng.range(1, 8);
              text = String.fromCharCodes(
                List.generate(n, (_) => rng.pick(units)),
              );
            } else if (roll < 0.4) {
              text = Gen.emojiSequence(rng, maxCount: 6);
            } else {
              text = Gen.richString(rng, 24);
            }
            return (
              isUser: rng.nextBool(),
              text: text,
              sentAtMs: Gen.timestampMs(rng),
            );
          });
        },
        property: (items) {
          final messages = <LunaChatMessage>[
            for (var i = 0; i < items.length; i++)
              LunaChatMessage(
                id: 'm_$i',
                sender: items[i].isUser ? LunaMessageSender.user : LunaMessageSender.ai,
                text: items[i].text,
                sentAtMs: items[i].sentAtMs,
                sentAtOffsetMinutes: 540,
                localDate: '2026-12-19',
              ),
          ];
          final turns = LunaChatEngine.callTurns(messages, 'call_x');
          for (final turn in turns) {
            final times = turn.messageTimes;
            if (times == null) continue;
            final contentBytes = utf8.encode(turn.content).length;
            expect(times, isNotEmpty);
            // Every messageTime offset must be in bounds and the last must match full content UTF-8 length.
            var prev = 0;
            for (final mt in times) {
              final bytes = mt.afterBytes;
              expect(bytes, greaterThanOrEqualTo(prev));
              expect(bytes, lessThanOrEqualTo(contentBytes));
              prev = bytes;
            }
            expect(
              times.last.afterBytes,
              contentBytes,
              reason: 'afterBytes=${times.last.afterBytes} != utf8.encode.length=$contentBytes for "${turn.content}"',
            );
          }
        },
      );
    });

    test('BUG-D25 / F-01: callWindow matches uncached full scan after in-place mutation', () {
      checkProperty<({int length, int mutateIdx, bool deferred, int prefix})>(
        'callWindow(source, call) equals uncached full scan even after mutating interior slot',
        bugId: 'BUG-D25/F-01',
        trials: 200,
        generate: (rng, _) {
          final length = rng.range(97, 140);
          final mid = length >> 1;
          var idx = rng.range(1, length - 2);
          if (idx == mid) idx = 1;
          return (
            length: length,
            mutateIdx: idx,
            deferred: rng.nextBool(),
            prefix: rng.range(0, 50),
          );
        },
        shrink: (v) sync* {
          if (v.length > 97) {
            yield (length: 97, mutateIdx: 1, deferred: v.deferred, prefix: 0);
          }
          if (v.mutateIdx > 1) {
            yield (length: v.length, mutateIdx: 1, deferred: v.deferred, prefix: v.prefix);
          }
        },
        format: (v) =>
            'length=${v.length}, mutateIdx=${v.mutateIdx}, toDeferred=${v.deferred}, prefix=${v.prefix}',
        property: (v) {
          final list = List<LunaChatMessage>.generate(
            v.length,
            (i) => LunaChatMessage(
              id: 'm_$i',
              sender: i.isEven ? LunaMessageSender.user : LunaMessageSender.ai,
              text: 'msg_$i',
              sentAtMs: 1000 + i * 1000,
              replyDeferred: v.deferred ? false : (i == v.mutateIdx),
            ),
            growable: false,
          );
          // Warm Expando cache.
          final before = LunaChatEngine.callWindow(list, 'c1', prefix: v.prefix);
          final refBefore = _referenceCallWindow(list, 'c1', prefix: v.prefix);
          expect(before.start, refBefore.start);
          expect(_turnSummary(before.turns), _turnSummary(refBefore.turns));

          // Mutate an interior index not in {0, length >> 1, length - 1}.
          list[v.mutateIdx] = LunaChatMessage(
            id: 'm_${v.mutateIdx}',
            sender: v.mutateIdx.isEven ? LunaMessageSender.user : LunaMessageSender.ai,
            text: 'msg_${v.mutateIdx}',
            sentAtMs: 1000 + v.mutateIdx * 1000,
            replyDeferred: v.deferred,
          );

          final after = LunaChatEngine.callWindow(list, 'c1', prefix: v.prefix);
          final refAfter = _referenceCallWindow(list, 'c1', prefix: v.prefix);
          expect(
            after.start,
            refAfter.start,
            reason: 'F-01 STALE CACHE: callWindow returned start=${after.start}, expected ${refAfter.start}',
          );
          expect(_turnSummary(after.turns), _turnSummary(refAfter.turns));
        },
      );
    });

    test('BUG-D19: LiveConversation ignores post-done deltas, rejects odd PCM & recovers output transcript', () async {
      await checkPropertyAsync<({
        List<int> pcmBytes,
        String streamTranscript,
        String outputTranscript,
        int extraDeltasAfterDone,
        bool cancelled,
      })>(
        'LiveConversation turn lifecycle honors done gate, odd-PCM rejection & output fallback',
        bugId: 'BUG-D19',
        trials: 200,
        generate: (rng, size) {
          final isOdd = rng.nextBool(0.2);
          final byteLen = isOdd ? rng.range(1, 5) * 2 + 1 : rng.range(1, 6) * 2;
          return (
            pcmBytes: List<int>.generate(byteLen, (_) => rng.nextInt(256)),
            streamTranscript: rng.nextBool(0.5) ? Gen.richString(rng, 16) : '',
            outputTranscript: rng.nextBool(0.7) ? Gen.richString(rng, 16) : 'hello',
            extraDeltasAfterDone: rng.range(0, 4),
            cancelled: rng.nextBool(0.2),
          );
        },
        property: (v) async {
          final saved = <(String, bool)>[];
          final failures = <String>[];
          final captions = <String>[];
          const config = VoiceConfig(
            'https://api.openai.com/v1',
            'k',
            'gpt-4o-mini-tts',
            'whisper-1',
            {},
            realtime: 'gpt-realtime',
          );
          final live = LiveConversation(
            config,
            'card_1',
            caption: captions.add,
            save: (text, isUser) async => saved.add((text, isUser)),
            onFailure: failures.add,
            onOpeningRejected: () {},
            onPhotoRejected: () {},
          );
          live.handle({'type': 'session.updated'});
          live.handle({
            'type': 'response.created',
            'response': {'id': 'r1'},
          });
          live.handle({
            'type': 'response.output_audio.delta',
            'response_id': 'r1',
            'item_id': 'item_1',
            'delta': base64Encode(Uint8List.fromList(v.pcmBytes)),
          });

          if (v.pcmBytes.length.isOdd) {
            expect(failures, isNotEmpty, reason: 'odd-length PCM must fail');
            expect(live.closed, isTrue);
            return;
          }

          if (v.streamTranscript.isNotEmpty) {
            live.handle({
              'type': 'response.output_audio_transcript.delta',
              'response_id': 'r1',
              'delta': v.streamTranscript,
            });
          }

          live.handle({
            'type': 'response.done',
            'response': {
              'id': 'r1',
              'status': v.cancelled ? 'cancelled' : 'completed',
              'output': [
                {
                  'id': 'item_1',
                  'role': 'assistant',
                  'content': [
                    {
                      'type': 'output_audio',
                      'transcript': v.outputTranscript,
                    },
                  ],
                },
              ],
            },
          });

          // Late deltas & duplicate done after response.done MUST be ignored!
          final captionsBefore = captions.length;
          for (var i = 0; i < v.extraDeltasAfterDone; i++) {
            live.handle({
              'type': 'response.output_audio_transcript.delta',
              'response_id': 'r1',
              'delta': 'LATE_LEAK',
            });
            live.handle({
              'type': 'response.output_audio.delta',
              'response_id': 'r1',
              'delta': base64Encode(Uint8List.fromList([0, 0])),
            });
            live.handle({
              'type': 'response.done',
              'response': {'id': 'r1', 'status': 'completed', 'output': <Object?>[]},
            });
          }
          expect(captions.length, captionsBefore);

          // Pump microtasks for _finish().
          await Future<void>.delayed(Duration.zero);
          await Future<void>.delayed(Duration.zero);

          if (v.cancelled) {
            expect(saved, isEmpty);
          } else {
            final expected = v.streamTranscript.trim().isNotEmpty
                ? v.streamTranscript
                : v.outputTranscript;
            if (expected.trim().isEmpty) {
              expect(failures, isNotEmpty);
            } else {
              expect(failures, isEmpty);
              expect(saved.single.$1, expected.trim());
              expect(saved.single.$2, isFalse);
              expect(saved.single.$1.contains('LATE_LEAK'), isFalse);
            }
          }
          live.close();
        },
      );
    });
  });
}
