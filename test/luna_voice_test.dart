import 'dart:async';
import 'dart:io';
import 'dart:typed_data' show Endian;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/luna_chat_engine.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/voice_call_screen.dart';
import 'package:luna/screens/model_config_controls.dart';
import 'package:luna/screens/voice_model_screen.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_voice.dart';
import 'package:luna/services/voice_socket.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/luna_voice_widgets.dart';

const _config = VoiceConfig(
  'https://example.invalid/v1',
  'fixture',
  'speech',
  'listen',
  {'card': (voice: 'river', speed: 1.2)},
);
const _channel = MethodChannel('com.luna.luna/voice');
Uint8List _wav() {
  final bytes = Uint8List(32044);
  final view = ByteData.sublistView(bytes);
  for (final e in {0: 'RIFF', 8: 'WAVEfmt ', 36: 'data'}.entries) {
    bytes.setAll(e.key, e.value.codeUnits);
  }
  for (final e in {4: 32036, 16: 16, 24: 16000, 28: 32000, 40: 32000}.entries) {
    view.setUint32(e.key, e.value, Endian.little);
  }
  for (final e in {20: 1, 22: 1, 32: 2, 34: 16, 44: 30000}.entries) {
    view.setUint16(e.key, e.value, Endian.little);
  }
  return bytes;
}

class _VoiceWire extends StreamView<dynamic> implements WebSocket {
  _VoiceWire(super.stream);
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _Speech extends DeepSeekSpeech {
  _Speech(this.success, {this.frameSize = 4800})
    : super(
        const VoiceConfig('https://api.deepseek.com', 'fixture', '', '', {}),
        'a',
      );
  final bool success;
  final int frameSize;
  final wire = StreamController<dynamic>();
  final sent = <String>[];
  @override
  Future<WebSocket> open() async => _VoiceWire(wire.stream);
  @override
  void send(Map<String, dynamic> event) {
    sent.add(event['event'] as String);
    if (event['event'] == 'text') {
      wire.add(Uint8List(frameSize));
    } else {
      if (success) wire.add('{"event":"finish","code":"success"}');
      wire.close();
    }
  }
}

class _Live extends LiveConversation {
  _Live({
    VoiceConfig? config,
    VoidCallback? rejected,
    VoidCallback? cancelled,
    Future<void> Function(String, bool)? save,
    super.photoTimeout = const Duration(seconds: 60),
  }) : super(
         config ??
             const VoiceConfig(
               'https://api.openai.com',
               'fixture',
               '',
               '',
               {},
               realtime: 'gpt-realtime',
             ),
         'card',
         caption: (_) {},
         save: save ?? (text, user) async => fail('unexpected transcript'),
         onFailure: fail,
         onOpeningRejected: () {},
         onPhotoRejected: rejected ?? () => fail('unexpected photo rejection'),
         onPhotoCancelled: cancelled,
       );
  final sent = <String>[];
  @override
  void send(Map<String, dynamic> event) {
    sent.add(event['type'] as String);
    events.add(event);
  }

  final events = <Map<String, dynamic>>[];
}

class _Api extends RustLibApi {
  int transcripts = 0, answers = 0, syntheses = 0;
  final openings = <bool>[];
  final history = <List<ChatTurnInput>>[];
  final cancelled = <int>[];
  late final first = Completer<String>();
  String? heard;
  @override
  int crateApiLunaCoreStartLunaRequest() => answers + 1;
  @override
  void crateApiLunaCoreCancelLunaRequest({required int id}) =>
      cancelled.add(id);
  final catalogs = <String>[];
  @override
  Future<List<String>> crateApiVoiceVoiceModels({
    required String base,
    required String key,
  }) async {
    catalogs.add(base);
    return ['breeze-tts-2', 'breeze-tts-1'];
  }

  @override
  Future<String> crateApiVoiceTranscribeVoice({
    required String base,
    required String key,
    required String model,
    required List<int> audio,
  }) async => heard ?? '语音${++transcripts}';
  @override
  Future<Uint8List> crateApiVoiceSynthesizeVoice({
    required String base,
    required String key,
    required String model,
    required String voice,
    required double speed,
    required String text,
  }) async {
    expect(voice, 'river');
    expect(speed, 1.2);
    syntheses++;
    return _wav();
  }

  @override
  Stream<String> crateApiChatCompletionCallVoiceCallReply({
    required String cardId,
    String? conversationId,
    required List<ChatTurnInput> messages,
    required int retainedStart,
    required String localTime,
    int? requestId,
    required bool opening,
  }) async* {
    openings.add(opening);
    history.add(messages);
    yield ++answers == 1 ? await first.future : '第二句';
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _Conversation extends Fake implements LunaChatEngine {
  @override
  void Function(String, {bool isError})? get onToast => null;

  final lines = <String>[];
  final messages = <LunaChatMessage>[];
  final records = <(String, bool)>[];
  @override
  Future<void> finishCall(
    String card,
    String call,
    Duration elapsed, {
    required bool userInitiated,
  }) async {
    records.add((call, userInitiated));
  }

  @override
  Future<String> appendCallLine(
    String card,
    String call,
    String text, {
    required bool user,
    LunaPickedPhoto? photo,
  }) async {
    if (photo == null) lines.add(text);
    final id = 'm${messages.length}';
    messages.add(
      LunaChatMessage(
        id: id,
        sender: user ? LunaMessageSender.user : LunaMessageSender.ai,
        callId: call,
        text: text,
        photos: [?photo],
      ),
    );
    return id;
  }

  @override
  LunaConversationSummary? conversationForCard(String cardId) => null;
  @override
  ({List<ChatTurnInput> turns, int start}) callHistory(
    String card,
    String call, {
    Map<String, LunaEncodedPhoto> photos = const {},
  }) => (
    turns: LunaChatEngine.callTurns(messages, call, photos: photos),
    start: 0,
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final messenger =
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
  late _Api api;
  late List<String> calls;
  setUp(() {
    calls = [];
    api = _Api();
    LunaVoice.config.value = _config;
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
    messenger.setMockMethodCallHandler(_channel, (call) async {
      calls.add(call.method);
      return switch (call.method) {
        'permission' || 'play' || 'pcmDrain' => true,
        'pcmStop' => 180,
        'finish' => _wav(),
        _ => null,
      };
    });
  });
  tearDown(() {
    LunaVoice.config.value = null;
    messenger.setMockMethodCallHandler(_channel, null);
  });
  test(
    'native services, role voice IDs and model filters stay independent',
    () {
      expect(
        VoiceProvider.of('https://api.deepseek.com.invalid'),
        VoiceProvider.compatible,
      );
      expect(
        VoiceProvider.of('https://api.deepseek.com/v1'),
        VoiceProvider.deepSeek,
      );
      expect(
        VoiceProvider.of('https://work.cn-beijing.maas.aliyuncs.com'),
        VoiceProvider.ali,
      );
      expect(VoiceProvider.miniMax.canHear, isFalse);
      final silicon = VoiceProvider.silicon;
      expect(
        silicon.voiceId('claire', silicon.tts),
        'FunAudioLLM/CosyVoice2-0.5B:claire',
      );
      for (final id in ['deepseek-flash', 'gpt-realtime', 'gpt-4o']) {
        expect(VoiceProvider.matches(id, synthesis: true), isFalse);
        expect(VoiceProvider.matches(id, synthesis: false), isFalse);
      }
      expect(VoiceProvider.matches('speech-to-text', synthesis: true), isFalse);
      expect(VoiceProvider.matches('whisper-1', synthesis: false), isTrue);
      expect(VoiceProvider.matches('gpt-4o-mini-tts', synthesis: true), isTrue);
      final slow = VoiceWave.withSpeed(_wav(), .5);
      expect(VoiceWave.playbackSpeed(slow), .5);
      expect(VoiceWave.parse(slow).seconds, 2);
      expect(VoiceWave.parse(slow).peaks.first, 1);
    },
  );
  testWidgets('Voice picker keeps its surface while reversing and closing', (
    tester,
  ) async {
    await tester.pumpWidget(
      const MaterialApp(home: VoiceModelScreen(cardId: 'card')),
    );
    await tester.pumpAndSettle();
    await tester.enterText(
      find.byType(TextField).first,
      'https://api.deepseek.com',
    );
    await tester.pumpAndSettle();
    final row = find.text('角色音色');
    final panel = find.byKey(LunaModelPicker.panelKey);
    double height() => tester.getSize(panel).height;
    double sliderY() => tester.getTopLeft(find.byType(Slider)).dy;
    final base = sliderY();
    await tester.tap(row);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 80));
    final opening = height();
    expect(opening, greaterThan(0));
    expect(sliderY(), greaterThan(base));
    await tester.pumpAndSettle();
    final full = height();
    expect(opening, lessThan(full));

    await tester.tap(row);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 80));
    final closing = height();
    expect(closing, inExclusiveRange(0, full));
    expect(find.text('暗潮'), findsOneWidget);
    expect(
      find.descendant(of: panel, matching: find.text('海星')).hitTestable(),
      findsNothing,
    );
    await tester.tap(row);
    await tester.pump();
    expect(height(), closeTo(closing, .01));
    await tester.pumpAndSettle();
    expect(height(), full);

    await tester.tap(find.text('暗潮'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 80));
    expect(height(), inExclusiveRange(0, full));
    await tester.pumpAndSettle();
    expect(panel, findsNothing);
    expect(sliderY(), base);
    expect(find.text('暗潮'), findsOneWidget);
  });
  test('only Breeze replaces obsolete compatible defaults', () {
    VoiceConfig decoded(String base) => VoiceConfig.decode(
      VoiceConfig(base, 'fixture', 'tts-1', 'whisper-1', {
        'card': (voice: 'alloy', speed: 1.25),
        'other': (voice: 'voc_custom', speed: .95),
      }).encode(),
    );
    final breeze = decoded('https://api.breeze.blue/v1');
    expect(breeze.provider, VoiceProvider.breeze);
    expect(breeze.tts, 'breeze-tts-2');
    expect(breeze.stt, isEmpty);
    expect(breeze.style('card'), (voice: '', speed: 1.25));
    expect(breeze.style('other').voice, 'voc_custom');
    final compatible = decoded('https://api.breeze.blue.example.org/v1');
    expect(compatible.provider, VoiceProvider.compatible);
    expect(compatible.tts, 'tts-1');
    expect(compatible.stt, 'whisper-1');
    expect(compatible.style('card').voice, 'alloy');
  });

  testWidgets('Breeze fetch and selection never leak into DeepSeek', (
    tester,
  ) async {
    await tester.pumpWidget(
      const MaterialApp(home: VoiceModelScreen(cardId: 'card')),
    );
    await tester.pumpAndSettle();
    final address = find.byType(TextField).first;
    final secret = find.byType(TextField).at(1);
    await tester.enterText(address, 'https://api.breeze.blue/v1');
    await tester.pumpAndSettle();
    await tester.enterText(secret, 'fixture');
    expect(find.text('识别模型'), findsNothing);
    expect(find.text('音色 ID'), findsOneWidget);
    final button = find.byKey(const Key('luna_voice_fetch'));
    await tester.ensureVisible(button);
    await tester.tap(button);
    await tester.pumpAndSettle();
    expect(api.catalogs, ['https://api.breeze.blue/v1']);
    await tester.tap(find.byTooltip('选择模型'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('breeze-tts-1'));
    await tester.pumpAndSettle();
    expect(
      tester.widget<TextField>(find.byType(TextField).at(2)).controller!.text,
      'breeze-tts-1',
    );
    await tester.enterText(address, 'https://api.deepseek.com');
    await tester.pumpAndSettle();
    expect(tester.widget<TextField>(secret).controller!.text, isEmpty);
    expect(find.text('海星'), findsOneWidget);
    expect(find.text('音色 ID'), findsNothing);
    expect(find.text('获取模型'), findsNothing);
    expect(find.text('合成模型'), findsNothing);
    expect(api.catalogs, hasLength(1));
  });

  testWidgets(
    'DeepSeek hides irrelevant fields and clears stale credentials on provider switch',
    (tester) async {
      await tester.pumpWidget(
        const MaterialApp(home: VoiceModelScreen(cardId: 'card')),
      );
      await tester.pumpAndSettle();
      final address = find.byType(TextField).first;
      await tester.enterText(address, 'https://api.deepseek.com/v1');
      await tester.pumpAndSettle();
      expect(find.text('合成模型'), findsNothing);
      expect(find.text('识别模型'), findsNothing);
      expect(find.text('获取模型'), findsNothing);
      expect(
        tester.widget<TextField>(find.byType(TextField).at(1)).controller!.text,
        isEmpty,
      );
      await tester.tap(find.text('海星'));
      await tester.pumpAndSettle();
      final panel = find.byKey(LunaModelPicker.panelKey);
      expect(panel, findsOneWidget);
      expect(
        tester.getTopLeft(panel).dy,
        greaterThan(tester.getBottomLeft(find.text('角色音色')).dy),
      );
      expect(
        tester.getBottomLeft(panel).dy,
        lessThan(tester.getTopLeft(find.byType(Slider)).dy),
      );
      expect(find.byType(PopupMenuItem<String>), findsNothing);
      await tester.tap(find.text('暗潮'));
      await tester.pumpAndSettle();
      expect(find.text('暗潮'), findsOneWidget);
      expect(panel, findsNothing);
      await tester.enterText(address, 'https://api.openai.com/v1');
      await tester.pumpAndSettle();
      expect(find.text('通话模型'), findsOneWidget);
      expect(find.text('沿用文本模型'), findsOneWidget);
      expect(find.text('暗潮'), findsNothing);
      await tester.tap(find.text('通话模型'));
      await tester.pumpAndSettle();
      expect(find.text('gpt-realtime'), findsOneWidget);
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(panel, findsNothing);
      expect(find.text('通话模型'), findsOneWidget);
    },
  );
  test('DeepSeek keeps the configured origin; native sessions use separate wire formats', () {
    const deep = VoiceConfig(
      'https://api.deepseek.com/v1',
      'fixture',
      'deepseek-flash',
      'deepseek-flash',
      {'a': (voice: 'tide', speed: 1.3)},
    );
    expect(
      voiceSocketUri(deep, 'a').toString(),
      'wss://api.deepseek.com/v1/tools/tts?voice_id=tide&format=pcm',
    );
    expect(deep.style('b').voice, 'stella');
    for (final host in ['api.openai.com', 'dashscope.aliyuncs.com']) {
      final origin = 'https://$host';
      final p = VoiceProvider.of(origin);
      final config = VoiceConfig.decode(
        VoiceConfig(
          origin,
          'fixture',
          p.tts,
          p.stt,
          {},
          realtime: p.realtime(origin).first,
        ).encode(),
      );
      expect(config.live, isTrue);
      final uri = voiceSocketUri(config, 'a');
      expect(uri.host, host);
      expect(uri.queryParameters['model'], p.realtime(origin).first);
      final session =
          liveSession(config, 'a', '记忆')['session'] as Map<String, Object?>;
      expect(session['instructions'], '记忆');
      final audio = session['audio'] as Map<String, Object?>;
      final input = audio['input'] as Map<String, Object?>;
      final format = input['format'] as Map<String, Object?>;
      expect(
        format[p == VoiceProvider.ali ? 'sample_rate' : 'rate'],
        p == VoiceProvider.ali ? 16000 : 24000,
      );
    }
  });
  test(
    'final audio item supplies its own transcript once while draining',
    () async {
      final saved = <String>[];
      final session = LiveConversation(
        _config,
        'card',
        caption: (_) {},
        save: (text, user) async => saved.add(text),
        onFailure: fail,
        onOpeningRejected: () {},
        onPhotoRejected: () {},
      );
      session.handle({'type': 'session.updated'});
      session.handle({
        'type': 'response.created',
        'response': {'id': 'r'},
      });
      final pcm = {
        'type': 'response.audio.delta',
        'response_id': 'r',
        'item_id': 'a',
        'delta': 'AQI=',
      };
      session.handle(pcm);
      final done = {
        'type': 'response.done',
        'response': {
          'id': 'r',
          'status': 'completed',
          'output': [
            for (final id in ['old', 'a'])
              {
                'id': id,
                'role': 'assistant',
                'content': [
                  {'type': 'audio', 'transcript': id},
                ],
              },
          ],
        },
      };
      session.handle(done);
      session.handle(pcm);
      session.handle(done);
      await Future<void>.delayed(Duration.zero);
      expect(saved, ['a']);
      expect(calls, ['pcmStart', 'pcm', 'pcmDrain']);
      session.close();
    },
  );
  test('realtime saves only played speech and ignores late deltas and closed sessions', () async {
    const config = VoiceConfig(
      'https://api.openai.com',
      'fixture',
      'tts-1',
      'whisper-1',
      {},
      realtime: 'gpt-realtime',
    );
    final saved = <String>[];
    final session = LiveConversation(
      config,
      'a',
      caption: (_) {},
      save: (text, user) async {
        saved.add(text);
      },
      onFailure: fail,
      onOpeningRejected: () => fail('unexpected rejection'),
      onPhotoRejected: () => fail('unexpected photo rejection'),
    );
    session.handle({'type': 'session.updated'});
    session.handle({'type': 'input_audio_buffer.committed', 'item_id': 'late'});
    void reply(String id) {
      session.handle({
        'type': 'response.created',
        'response': {'id': id},
      });
      session.handle({
        'type': 'response.output_audio.delta',
        'response_id': id,
        'delta': 'AQI=',
      });
      session.handle({
        'type': 'response.output_audio_transcript.done',
        'response_id': id,
        'transcript': id,
      });
    }

    void done(String id) => session.handle({
      'type': 'response.done',
      'response': {'id': id, 'status': 'completed'},
    });
    reply('打断');
    session.handle({'type': 'input_audio_buffer.speech_started'});
    done('打断');
    reply('听完');
    done('听完');
    await Future<void>.delayed(Duration.zero);
    expect(saved, isEmpty);
    session.handle({
      'type': 'conversation.item.input_audio_transcription.completed',
      'item_id': 'late',
      'transcript': '你好',
    });
    session.handle({
      'type': 'conversation.item.input_audio_transcription.completed',
      'item_id': 'late',
      'transcript': '你好',
    });
    session.handle({'type': 'input_audio_buffer.committed', 'item_id': 'late'});
    await Future<void>.delayed(Duration.zero);
    session.close();
    reply('挂断后');
    done('挂断后');
    expect(saved, ['你好', '听完']);
    expect(
      calls,
      containsAllInOrder([
        'pcmStart',
        'pcm',
        'pcmStop',
        'pcmStart',
        'pcm',
        'pcmDrain',
      ]),
    );
  });
  test(
    'late clip reads never interrupt a newer clip or restart after stop',
    () async {
      final first = Completer<Uint8List>();
      final late = LunaVoice.playClip('old', () => first.future);
      expect(await LunaVoice.playClip('latest', () async => _wav()), isTrue);
      first.complete(_wav());
      expect(await late, isFalse);
      final next = LunaVoice.playClip('pending', () async => _wav());
      await LunaVoice.stop();
      expect(await next, isFalse);
      expect(calls, ['play', 'stop']);
      expect(LunaVoice.playing.value, isNull);
    },
  );
  test(
    'hanging up while connecting does not reopen the audio output',
    () async {
      final speech = _Speech(true);
      final reply = speech.play(Stream.value('晚到的回复'), (_) {});
      speech.close();
      await expectLater(reply, throwsA('通话已结束'));
      expect(calls, isEmpty);
      expect(speech.sent, isEmpty);
    },
  );
  test(
    'DeepSeek cannot commit empty or malformed PCM on a success event',
    () async {
      for (final size in [0, 1]) {
        await expectLater(
          _Speech(true, frameSize: size).play(Stream.value('试音'), (_) {}),
          throwsA(size == 0 ? '语音服务未返回音频' : '语音数据损坏'),
        );
      }
      expect(calls, isEmpty);
    },
  );
  test('DeepSeek streams two clauses through one socket, requiring a finish event and drain', () async {
    final speech = _Speech(true);
    final text = await speech.play(
      Stream.fromIterable(['早啊。', '出门了吗？']),
      (_) {},
    );
    expect(text, '早啊。出门了吗？');
    expect(speech.sent, ['text', 'text', 'finish_text']);
    expect(calls, ['pcmStart', 'pcm', 'pcm', 'pcmDrain']);
    await expectLater(
      _Speech(false).play(Stream.value('没播完。'), (_) {}),
      throwsA('语音流提前结束'),
    );
  });
  test(
    'voice styles persist independently and waveform reflects PCM samples',
    () {
      final decoded = VoiceConfig.decode(_config.encode());
      expect(decoded.style('card'), (voice: 'river', speed: 1.2));
      expect(decoded.style('other').speed, 1);
      final wave = VoiceWave.parse(_wav());
      expect(wave.seconds, 1);
      expect(wave.peaks.first, 1);
      expect(wave.peaks.last, 0);
      expect(() => VoiceWave.parse(Uint8List(7)), throwsFormatException);
    },
  );
  test(
    'owned WAV and transcript survive group sync, copies and deletion',
    () async {
      final root = await Directory.systemTemp.createTemp('voice_test');
      LunaChatStorage.storageDirOverride = root.path;
      addTearDown(() async {
        LunaChatStorage.resetForTest();
        await root.delete(recursive: true);
      });
      final dm = LunaChatStorage.voicePath('chat_1', 'mic_1');
      final saving = LunaChatStorage.saveVoice(dm, _wav());
      await LunaChatStorage.flushForBackup();
      expect(
        await (await LunaChatStorage.voiceFile(dm)).length(),
        _wav().length,
      );
      await saving;
      await LunaChatStorage.deleteConversationMedia('chat_1');
      expect(await (await LunaChatStorage.voiceFile(dm)).exists(), isFalse);
      final path = LunaChatStorage.voicePath('group_a', 'gmsg_1', group: true);
      final message = LunaChatMessage(
        id: 'gmsg_1',
        text: '早安',
        sender: LunaMessageSender.ai,
        voicePath: path,
        groupPosition: 1,
      );
      await LunaChatStorage.saveVoice(path, _wav());
      await LunaChatStorage.saveGroupMessages('group_a', [
        message.copyWith(reactionEmoji: '👍'),
      ]);
      expect(
        (await LunaChatStorage.loadGroupMessages('group_a')).single.voicePath,
        path,
      );
      expect((await LunaChatStorage.groupVoices('group_a'))['gmsg_1'], path);
      await expectLater(
        LunaChatStorage.voiceFile('luna_chat_media/../voice_x.wav'),
        throwsFormatException,
      );
      await LunaChatStorage.discardGroupMedia('group_a', 'gmsg_1');
      expect(await LunaChatStorage.groupVoices('group_a'), isEmpty);
    },
  );
  testWidgets('model page shows the active character speed and masks its key', (
    tester,
  ) async {
    await tester.pumpWidget(
      const MaterialApp(home: VoiceModelScreen(cardId: 'card')),
    );
    await tester.pump(const Duration(milliseconds: 400));
    expect(find.text('语音模型'), findsOneWidget);
    expect(tester.widget<Slider>(find.byType(Slider)).value, 1.2);
    expect(
      tester
          .widgetList<TextField>(find.byType(TextField))
          .where((e) => e.obscureText)
          .single
          .controller!
          .text,
      'fixture',
    );
    await tester.tap(find.text('试听'));
    await tester.pump();
    expect(api.syntheses, 1);
    expect(api.transcripts, 0);
    await tester.pumpAndSettle();
    await tester.tap(find.text('测试识别'));
    await tester.pump();
    expect(api.transcripts, 1);
    expect(api.syntheses, 1);
  });
  testWidgets(
    'switching to hold preserves draft; cancel, preview and send recognize only once',
    (tester) async {
      final draft = TextEditingController(text: '半句草稿');
      addTearDown(draft.dispose);
      final sent = <String>[];
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            bottomNavigationBar: LiquidGlassInputBar(
              controller: draft,
              onVoice: (text, bytes) async {
                sent.add(text);
                return true;
              },
            ),
          ),
        ),
      );
      await tester.tap(find.byKey(const ValueKey('wave')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 350));
      expect(find.text('按住说话'), findsOneWidget);
      Future<void> hold(Offset delta) async {
        final gesture = await tester.startGesture(
          tester.getCenter(find.byType(VoiceHold)),
        );
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 400));
        await gesture.moveBy(delta);
        await tester.pump();
        await gesture.up();
        await tester.pump();
      }

      await hold(const Offset(0, -85));
      expect(api.transcripts, 0);
      expect(calls, contains('finish'));
      await hold(const Offset(-86, 0));
      expect(api.transcripts, 0);
      await tester.tap(find.text('试听'));
      await tester.pump();
      expect(calls, contains('play'));
      await tester.tap(find.text('发送'));
      await tester.pump();
      expect(sent, ['语音1']);
      await hold(Offset.zero);
      expect(sent, ['语音1', '语音2']);
      await tester.tap(find.byKey(const ValueKey('keyboard')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 350));
      expect(find.text('半句草稿'), findsOneWidget);
    },
  );
  test(
    'call history preserves channel changes without inventing a user turn',
    () {
      const messages = [
        LunaChatMessage(
          id: 'a',
          sender: LunaMessageSender.ai,
          text: '之前的电话',
          callId: 'old',
        ),
        LunaChatMessage(
          id: 'b',
          sender: LunaMessageSender.user,
          text: '方便吗',
          voicePath: 'clip',
        ),
        LunaChatMessage(
          id: 'c',
          sender: LunaMessageSender.ai,
          text: '可以打来',
          sentAtMs: 3600000,
          sentAtOffsetMinutes: 480,
        ),
        LunaChatMessage(
          id: 'd',
          sender: LunaMessageSender.user,
          text: '听得到吗',
          callId: 'new',
        ),
        LunaChatMessage(
          id: 'e',
          sender: LunaMessageSender.ai,
          text: '听到了',
          callId: 'new',
        ),
      ];
      final before = LunaChatEngine.callTurns(messages.take(3), 'new');
      final after = LunaChatEngine.callTurns(messages, 'new');
      expect(
        before.last.messageTimes!.single.sentAt,
        startsWith('1970-01-01T09:00:00.'),
      );
      expect(after[2].messageTimes, before.last.messageTimes);
      expect(after.last.messageTimes, isNull);
      expect(before.map((m) => m.content), after.take(3).map((m) => m.content));
      expect(after.map((m) => m.content), [
        '[此前通话] 之前的电话',
        '[语音条] 方便吗',
        '[文字 1970-01-01T09:00:00] 可以打来',
        '[本次通话] 听得到吗',
        '听到了',
      ]);
      expect(after.map((m) => m.bubbles!.single.kind), [
        ChatBubbleKind.call,
        ChatBubbleKind.voice,
        ChatBubbleKind.normal,
        ChatBubbleKind.call,
        ChatBubbleKind.call,
      ]);
      expect(after.map((m) => m.bubbles!.single.text), [
        '之前的电话',
        '方便吗',
        '可以打来',
        '听得到吗',
        '听到了',
      ]);
      expect(after[2].bubbles!.single.sentAt, before.last.messageTimes!.single.sentAt);
      expect(after.last.bubbles!.single.sentAt, isNull);
      expect(after.every((m) => m.images.isEmpty), isTrue);
      final withPhoto = LunaChatEngine.callTurns(
        const [
          LunaChatMessage(
            id: 'p_old',
            sender: LunaMessageSender.user,
            callId: 'old',
            photos: [LunaPickedPhoto(path: '/old.jpg', name: 'old.jpg')],
          ),
        ],
        'new',
      );
      expect(withPhoto.single.bubbles!.single.kind, ChatBubbleKind.call);
      expect(withPhoto.single.bubbles!.single.text, isEmpty);
      expect(withPhoto.single.bubbles!.single.hasUnencodedPhoto, isTrue);
      expect(withPhoto.single.bubbles!.single.images, isEmpty);
      expect(LunaChatEngine.callTurns([], 'new'), isEmpty);
    },
  );
  test('call clock changes to hours at exactly one hour', () {
    expect(callDuration(Duration.zero), '00:00');
    expect(callDuration(const Duration(seconds: 3599)), '59:59');
    expect(callDuration(const Duration(hours: 1)), '01:00:00');
    expect(callDuration(const Duration(seconds: 86399)), '23:59:59');
  });
  testWidgets(
    'mini call survives navigation, restores and ends without popping chat',
    (tester) async {
      final chat = _Conversation();
      await tester.pumpWidget(
        MaterialApp(
          builder: (_, child) => VoiceCallLayer(child: child!),
          home: Scaffold(
            body: Builder(
              builder: (context) => Column(
                children: [
                  TextButton(
                    onPressed: () => VoiceCallLayer.dial(context, chat, 'card'),
                    child: const Text('拨打'),
                  ),
                  TextButton(
                    onPressed: () => Navigator.push(
                      context,
                      MaterialPageRoute<void>(
                        builder: (_) => const Scaffold(body: Text('其他页面')),
                      ),
                    ),
                    child: const Text('切换'),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
      await tester.tap(find.text('拨打'));
      await tester.pumpAndSettle();
      await tester.tap(find.byTooltip('最小化通话'));
      await tester.pumpAndSettle();
      final tile = find.byKey(const Key('luna_mini_call'));
      expect(tile, findsOneWidget);
      expect(
        find.descendant(of: tile, matching: find.textContaining(':')),
        findsOneWidget,
      );
      final initial = tester.getCenter(tile);
      await tester.drag(tile, const Offset(-160, 100));
      await tester.pumpAndSettle();
      expect(tester.getCenter(tile).dx, lessThan(initial.dx));
      await tester.tap(find.text('切换'));
      await tester.pumpAndSettle();
      expect(find.text('其他页面'), findsOneWidget);
      expect(tile, findsOneWidget);
      await tester.tap(tile);
      await tester.pumpAndSettle();
      expect(find.byTooltip('挂断'), findsOneWidget);
      expect(calls.where((c) => c == 'call'), hasLength(1));
      expect(calls, isNot(contains('end')));
      expect(chat.records, isEmpty);
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(tile, findsOneWidget);
      LunaVoice.events.add(const MethodCall('ended'));
      await tester.pumpAndSettle();
      expect(tile, findsNothing);
      expect(find.text('其他页面'), findsOneWidget);
      expect(LunaVoice.activeCall, isNull);
      expect(chat.records.single.$2, isTrue);
    },
  );
  test(
    'realtime greeting yields to speech, rejects late audio and never retries',
    () {
      final early = _Live();
      early.handle({'type': 'input_audio_buffer.speech_started'});
      early.greet();
      expect(early.sent, isEmpty);
      early.close();
      final live = _Live();
      live.greet();
      live.greet();
      live.handle({'type': 'input_audio_buffer.speech_started'});
      live.handle({
        'type': 'response.created',
        'response': {'id': 'late'},
      });
      live.handle({
        'type': 'response.audio.delta',
        'response_id': 'late',
        'delta': 'AQI=',
      });
      expect(live.sent, ['response.create', 'response.cancel']);
      expect(calls, isNot(contains('pcmStart')));
      live.close();
      final rejected = _Live();
      rejected.greet();
      rejected.handle({
        'type': 'error',
        'error': {'event_id': 'luna_opening'},
      });
      rejected.greet();
      expect(rejected.closed, isFalse);
      expect(rejected.sent, ['response.create']);
      rejected.close();
    },
  );

  Future<_Conversation> dial(
    WidgetTester tester, {
    bool connected = true,
  }) async {
    final chat = _Conversation();
    await tester.pumpWidget(
      MaterialApp(
        builder: (_, child) => VoiceCallLayer(child: child!),
        home: Builder(
          builder: (context) => TextButton(
            onPressed: () => VoiceCallLayer.dial(context, chat, 'card'),
            child: const Text('拨打'),
          ),
        ),
      ),
    );
    await tester.tap(find.text('拨打'));
    await tester.pumpAndSettle();
    expect(calls.contains('call'), connected);
    return chat;
  }

  testWidgets('microphone denial does not create a completed call', (
    tester,
  ) async {
    messenger.setMockMethodCallHandler(_channel, (call) async {
      calls.add(call.method);
      return call.method == 'permission' ? false : null;
    });
    final chat = await dial(tester, connected: false);
    expect(chat.records, isEmpty);
    expect(find.text('拨打'), findsOneWidget);
  });

  const media = MethodChannel('com.luna.luna/media');
  const frame = LunaEncodedPhoto(mimeType: 'image/jpeg', base64Data: 'YWJj');
  test(
    'live images use session transport, yield to speech and isolate rejection',
    () async {
      var rejected = false;
      final live = _Live(rejected: () => rejected = true);
      await live.sharePhoto(frame, () async {});
      final item = live.events.single['item'] as Map<String, Object?>;
      final content = (item['content'] as List<Object?>).single
          as Map<String, Object?>;
      expect(
        content['image_url'],
        'data:image/jpeg;base64,YWJj',
      );
      live.handle({'type': 'conversation.item.added', 'item': item});
      expect(live.sent, ['conversation.item.create', 'response.create']);
      live.handle({
        'type': 'response.created',
        'response': {'id': 'photo'},
      });
      live.handle({
        'type': 'response.done',
        'response': {'id': 'photo', 'status': 'failed'},
      });
      expect(rejected, isTrue);
      expect(live.closed, isFalse);
      rejected = false;
      live.handle({'type': 'input_audio_buffer.speech_started'});
      await live.sharePhoto(frame, () async {});
      live.handle({
        'type': 'conversation.item.added',
        'item': live.events.last['item'],
      });
      expect(live.sent.where((e) => e == 'response.create'), hasLength(1));
      await live.sharePhoto(frame, () async {});
      live.handle({
        'type': 'error',
        'error': {'event_id': live.events.last['event_id']},
      });
      expect(rejected, isTrue);
      expect(live.closed, isFalse);
      live.close();
      final ali = _Live(
        config: const VoiceConfig(
          'https://dashscope.aliyuncs.com',
          'fixture',
          '',
          '',
          {},
          realtime: 'qwen3.5-omni-flash-realtime',
        ),
      );
      await expectLater(ali.sharePhoto(frame, () async {}), throwsA('请先打开麦克风'));
      ali.mic(Uint8List(16));
      await ali.sharePhoto(frame, () async {});
      expect(ali.sent, [
        'input_audio_buffer.append',
        'input_image_buffer.append',
      ]);
      expect(ali.events.last['image'], frame.base64Data);
      ali.close();
    },
  );

  test(
    'Ali photo commit lifecycle recovers cleanly across commit, errors, mute, timeout, close, and sequencing',
    () async {
      const aliConfig = VoiceConfig(
        'https://dashscope.aliyuncs.com',
        'fixture',
        '',
        '',
        {},
        realtime: 'qwen3.5-omni-flash-realtime',
      );
      int rejectedCount = 0;
      int cancelledCount = 0;
      final ali = _Live(
        config: aliConfig,
        rejected: () => rejectedCount++,
        cancelled: () => cancelledCount++,
        save: (_, _) async {},
        photoTimeout: const Duration(milliseconds: 60),
      );

      // 1. Mute prevents saving or sending.
      ali.mic(Uint8List(16));
      ali.setMuted(true);
      var saveCalled = false;
      await expectLater(
        ali.sharePhoto(frame, () async => saveCalled = true),
        throwsA('请先打开麦克风'),
      );
      expect(saveCalled, isFalse);

      // 2. Unmute -> send photo #1 -> duplicate blocked while pending.
      ali.setMuted(false);
      await ali.sharePhoto(frame, () async {});
      await expectLater(
        ali.sharePhoto(frame, () async {}),
        throwsA('上一张照片还在发送'),
      );

      // 3. Mute cancels pending uncommitted Ali photo so _photoId cannot wedge.
      ali.setMuted(true);
      expect(cancelledCount, 1);
      ali.setMuted(false);
      await ali.sharePhoto(frame, () async {});
      expect(ali.events.where((e) => e['type'] == 'input_image_buffer.append'), hasLength(2));

      // 4. Top-level event_id error clears _photoId without killing the call.
      final secondId = ali.events.last['event_id'] as String;
      ali.handle({
        'type': 'error',
        'event_id': secondId,
        'error': {'message': 'bad image'},
      });
      expect(rejectedCount, 1);
      expect(ali.closed, isFalse);

      // 5. Image-related error without event_id also recovers cleanly.
      await ali.sharePhoto(frame, () async {});
      ali.handle({
        'type': 'error',
        'error': {'code': 'InvalidImage', 'message': 'unsupported image format'},
      });
      expect(rejectedCount, 2);
      expect(ali.closed, isFalse);

      // 6. Timeout recovers stale pending photo so subsequent photo succeeds.
      await ali.sharePhoto(frame, () async {});
      await Future<void>.delayed(const Duration(milliseconds: 100));
      expect(rejectedCount, 3);
      expect(ali.closed, isFalse);
      await ali.sharePhoto(frame, () async {});

      // 7. Speech interruption before commit keeps photo pending, then commit + response.done completes it cleanly.
      ali.handle({'type': 'input_audio_buffer.speech_started'});
      ali.handle({
        'type': 'input_audio_buffer.committed',
        'item_id': 'ali_item_1',
      });
      ali.handle({
        'type': 'conversation.item.input_audio_transcription.completed',
        'item_id': 'ali_item_1',
        'transcript': '看看这张图',
      });
      // Malformed commit without item_id must not crash the session.
      ali.handle({'type': 'input_audio_buffer.committed'});
      ali.handle({
        'type': 'response.created',
        'response': {'id': 'ali_resp_1'},
      });
      ali.handle({
        'type': 'response.done',
        'response': {'id': 'ali_resp_1', 'status': 'failed'},
      });
      expect(rejectedCount, 4);
      expect(ali.closed, isFalse);

      // 8. Sequential photo #6 succeeds immediately after failed photo response.
      await ali.sharePhoto(frame, () async {});
      expect(ali.events.where((e) => e['type'] == 'input_image_buffer.append'), hasLength(6));
      ali.close();
      expect(ali.closed, isTrue);
      // Late timer or events after close are no-ops.
      await Future<void>.delayed(const Duration(milliseconds: 100));
      expect(rejectedCount, 4);
      // 9. Happy path: Ali photo commit -> spoken reply audio + transcript saved cleanly.
      final savedLines = <String>[];
      final aliHappy = LiveConversation(
        aliConfig,
        'card',
        caption: (_) {},
        save: (text, user) async => savedLines.add('${user ? "u" : "a"}:$text'),
        onFailure: fail,
        onOpeningRejected: () {},
        onPhotoRejected: () => fail('unexpected rejection on happy path'),
        photoTimeout: const Duration(seconds: 5),
      );
      addTearDown(aliHappy.close);
      aliHappy.handle({'type': 'session.updated'});
      aliHappy.mic(Uint8List(16));
      await aliHappy.sharePhoto(frame, () async {});
      aliHappy.handle({'type': 'input_audio_buffer.committed', 'item_id': 'u1'});
      aliHappy.handle({
        'type': 'conversation.item.input_audio_transcription.completed',
        'item_id': 'u1',
        'transcript': '你看这个',
      });
      aliHappy.handle({
        'type': 'response.created',
        'response': {'id': 'r1'},
      });
      aliHappy.handle({
        'type': 'response.audio.delta',
        'response_id': 'r1',
        'delta': 'AQI=',
      });
      aliHappy.handle({
        'type': 'response.output_audio_transcript.done',
        'response_id': 'r1',
        'transcript': '真好看',
      });
      aliHappy.handle({
        'type': 'response.done',
        'response': {'id': 'r1', 'status': 'completed'},
      });
      await Future<void>.delayed(Duration.zero);
      expect(savedLines, ['u:你看这个', 'a:真好看']);
      aliHappy.close();
    },
  );

  Future<void> pickCallPhoto(WidgetTester tester) async {
    messenger.setMockMethodCallHandler(
      media,
      (event) async => switch (event.method) {
        'pickPhoto' => {'path': '/test.jpg', 'name': 'test.jpg'},
        'encodePhotoForVision' => {
          'mimeType': 'image/jpeg',
          'base64': frame.base64Data,
        },
        _ => null,
      },
    );
    addTearDown(() => messenger.setMockMethodCallHandler(media, null));
    await tester.tap(find.bySemanticsLabel('分享照片'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('相册'));
    await tester.pumpAndSettle();
  }

  testWidgets('speaking as the photo arrives combines both into one reply', (
    tester,
  ) async {
    final chat = await dial(tester);
    await pickCallPhoto(tester);
    LunaVoice.events.add(const MethodCall('speech'));
    LunaVoice.events.add(MethodCall('utterance', _wav()));
    api.first.complete('看到了');
    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    final turns = api.history.last;
    expect(turns.first.images, isEmpty);
    expect(turns.first.bubbles!.single.images.single.base64Data, frame.base64Data);
    expect(turns.first.bubbles!.single.images.single.sourceMessageId, isNotNull);
    expect(turns.last.bubbles!.single.text, '语音1');
    expect(api.openings.where((v) => !v), hasLength(1));
    expect(chat.lines.first, '语音1');
    await tester.tap(find.byTooltip('挂断'));
    await tester.pumpAndSettle();
  });

  testWidgets(
    'photo in a call uses one visual reply and is not replayed on the next turn',
    (tester) async {
      final chat = await dial(tester);
      await pickCallPhoto(tester);
      expect(chat.messages.single.photos.single.name, 'test.jpg');
      expect(chat.messages.single.hasText, isFalse);
      api.first.complete('看到了');
      await tester.pump(const Duration(seconds: 1));
      await tester.pumpAndSettle();
      expect(
        api.history.last.last.bubbles!.single.images.single.base64Data,
        frame.base64Data,
      );
      expect(api.openings.where((v) => !v), hasLength(1));
      LunaVoice.events.add(const MethodCall('speech'));
      LunaVoice.events.add(MethodCall('utterance', _wav()));
      await tester.pumpAndSettle();
      expect(
        api.history.last.expand(
          (m) => [...m.images, ...?m.bubbles?.expand((b) => b.images)],
        ),
        isEmpty,
      );
      expect(api.history.last.first.bubbles!.single.hasUnencodedPhoto, isTrue);
      expect(api.history.last.first.content, contains('分享了一张照片'));
      await tester.tap(find.byTooltip('挂断'));
      await tester.pumpAndSettle();
    },
  );

  testWidgets('cancelling picker or finishing the call first sends nothing', (
    tester,
  ) async {
    final chat = await dial(tester);
    final pick = Completer<Object?>();
    messenger.setMockMethodCallHandler(
      media,
      (event) async => event.method == 'capturePhoto' ? pick.future : null,
    );
    addTearDown(() => messenger.setMockMethodCallHandler(media, null));
    for (final action in ['相册', '拍照']) {
      await tester.tap(find.bySemanticsLabel('分享照片'));
      await tester.pumpAndSettle();
      await tester.tap(find.text(action));
      await tester.pumpAndSettle();
    }
    LunaVoice.events.add(const MethodCall('ended'));
    pick.complete({'path': '/late.jpg', 'name': 'late.jpg'});
    await tester.pumpAndSettle();
    expect(chat.messages, isEmpty);
    expect(chat.records.single.$2, isTrue);
    expect(api.openings.where((v) => !v), isEmpty);
  });

  testWidgets(
    'connected call greets once, overlay access and restore do not redial',
    (tester) async {
      final chat = await dial(tester);
      expect(calls, isNot(contains('requestOverlay')));
      await tester.tap(find.text('开启跨应用小窗'));
      expect(calls, contains('requestOverlay'));
      LunaVoice.events.add(const MethodCall('overlay', false));
      await tester.pump();
      expect(find.text('开启跨应用小窗'), findsOneWidget);
      LunaVoice.events.add(const MethodCall('overlay', true));
      await tester.pump(const Duration(seconds: 1));
      api.first.complete('你到家了？');
      await tester.pump();
      expect(find.text('开启跨应用小窗'), findsNothing);
      expect(api.openings, [true]);
      expect(chat.lines, ['你到家了？']);
      expect(chat.records, isEmpty);
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      LunaVoice.events.add(const MethodCall('expand'));
      await tester.pumpAndSettle();
      await tester.pump(const Duration(seconds: 2));
      expect(find.byTooltip('挂断'), findsOneWidget);
      expect(api.openings, [true]);
      expect(calls.where((c) => c == 'call'), hasLength(1));
      await tester.tap(find.byTooltip('挂断'));
      LunaVoice.events.add(const MethodCall('ended'));
      await tester.pumpAndSettle();
      expect(chat.records, [(chat.messages.single.callId, true)]);
    },
  );

  testWidgets(
    'early speech cancels the pending greeting before ASR; hangup cancels timer',
    (tester) async {
      await dial(tester);
      LunaVoice.events.add(const MethodCall('candidate'));
      await tester.pump(const Duration(seconds: 2));
      expect(api.openings, isEmpty);
      LunaVoice.events.add(const MethodCall('ended'));
      await tester.pumpAndSettle();
      await dial(tester);
      LunaVoice.events.add(const MethodCall('ended'));
      await tester.pumpAndSettle();
      await tester.pump(const Duration(seconds: 2));
      expect(api.openings, isEmpty);
    },
  );

  testWidgets('even brief speech cancels an opening still in generation', (
    tester,
  ) async {
    final chat = await dial(tester);
    await tester.pump(const Duration(seconds: 1));
    expect(api.openings, [true]);
    LunaVoice.events.add(const MethodCall('candidate'));
    LunaVoice.events.add(MethodCall('brief', _wav()));
    api.first.complete('不应播放');
    await tester.pump();
    expect(api.openings, [true, false]);
    expect(api.syntheses, 1);
    expect(chat.lines, ['语音1', '第二句']);
    LunaVoice.events.add(const MethodCall('ended'));
    await tester.pumpAndSettle();
  });
  testWidgets(
    'call interruption drops stale speech, notification hangup stops future turns',
    (tester) async {
      final chat = await dial(tester);
      Future<void> speak() async {
        LunaVoice.events.add(const MethodCall('speech'));
        LunaVoice.events.add(MethodCall('utterance', _wav()));
        await tester.pump();
      }

      await speak();
      expect(api.answers, 1);
      api.heard = '嗯。';
      LunaVoice.events.add(const MethodCall('candidate'));
      LunaVoice.events.add(MethodCall('brief', _wav()));
      await tester.pump();
      expect(api.cancelled, isEmpty);
      expect(api.answers, 1);
      api.heard = null;
      await speak();
      api.first.complete('晚到的旧回复');
      await tester.pump();
      expect(api.cancelled, contains(1));
      expect(api.syntheses, 1);
      expect(chat.lines, ['语音1', '嗯。', '语音2', '第二句']);
      LunaVoice.events.add(const MethodCall('ended'));
      await tester.pumpAndSettle();
      await speak();
      expect(api.transcripts, 2);
      expect(find.text('拨打'), findsOneWidget);
    },
  );
}
