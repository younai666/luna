import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'luna_photo_picker.dart';
import 'luna_voice.dart';

Uri voiceSocketUri(VoiceConfig config, String card) {
  final origin = Uri.parse(config.base);
  if (origin.scheme != 'https' || origin.userInfo.isNotEmpty) {
    throw '语音服务需要 HTTPS';
  }
  final (path, query) = switch (config.provider) {
    VoiceProvider.deepSeek => (
      '/v1/tools/tts',
      {'voice_id': config.style(card).voice, 'format': 'pcm'},
    ),
    VoiceProvider.ali => ('/api-ws/v1/realtime', {'model': config.realtime}),
    VoiceProvider.openAI => ('/v1/realtime', {'model': config.realtime}),
    _ => throw '当前语音服务不支持实时连接',
  };
  return Uri(
    scheme: 'wss',
    host: origin.host,
    port: origin.hasPort ? origin.port : null,
    path: path,
    queryParameters: query,
  );
}

class VoiceSocket {
  VoiceSocket(this.config, this.card);
  final VoiceConfig config;
  final String card;
  WebSocket? _socket;
  final _client = HttpClient()..connectionTimeout = const Duration(seconds: 12);
  bool closed = false;
  Future<WebSocket> open() async {
    final socket = await WebSocket.connect(
      voiceSocketUri(config, card).toString(),
      customClient: _client,
      headers: {'Authorization': 'Bearer ${config.key}'},
    ).timeout(const Duration(seconds: 15));
    if (closed) {
      await socket.close();
      throw '通话已结束';
    }
    socket.pingInterval = const Duration(seconds: 20);
    return _socket = socket;
  }

  void send(Map<String, dynamic> data) {
    if (!closed) _socket?.add(jsonEncode(data));
  }

  void close() {
    if (closed) return;
    closed = true;
    _socket?.close();
    _client.close(force: true);
  }
}

class DeepSeekSpeech extends VoiceSocket {
  DeepSeekSpeech(super.config, super.card);
  Future<String> play(
    Stream<String> phrases,
    void Function(String) caption,
  ) async {
    final text = StringBuffer();
    Object? failure;
    final subscription = phrases.listen(
      (phrase) {
        text.write(phrase);
        caption(text.toString());
        send({'event': 'text', 'text': phrase});
      },
      onError: (Object error) {
        failure = error;
        close();
      },
      onDone: () => send({'event': 'finish_text'}),
      cancelOnError: true,
    );
    try {
      subscription.pause();
      // ignore: close_sinks - Owned by base class and closed in close().
      final socket = await open();
      if (closed) throw '通话已结束';
      subscription.resume();
      var received = false;
      await for (final event in socket.timeout(const Duration(seconds: 40))) {
        if (closed) break;
        if (event is List<int>) {
          if (event.isEmpty) continue;
          if (event.length.isOdd) throw '语音数据损坏';
          if (!received) {
            await LunaVoice.command('pcmStart', config.style(card).speed);
            if (closed) break;
            received = true;
          }
          await LunaVoice.command(
            'pcm',
            event is Uint8List ? event : Uint8List.fromList(event),
          );
          continue;
        }
        final result = jsonDecode(event as String);
        if (result is! Map<String, Object?> ||
            result['event'] != 'finish' ||
            result['code'] != 'success') {
          throw '语音合成中断';
        }
        if (!received) throw '语音服务未返回音频';
        if (await LunaVoice.drain() && !closed) return text.toString();
        break;
      }
      throw failure ?? '语音流提前结束';
    } finally {
      await subscription.cancel();
      close();
    }
  }
}

Map<String, dynamic> liveSession(
  VoiceConfig config,
  String card,
  String instructions,
) {
  final voice = config.style(card).voice;
  final ali = config.provider == VoiceProvider.ali;
  final nested = config.realtime.startsWith('qwen3.8-');
  return {
    'type': 'session.update',
    'session': {
      'instructions': instructions,
      if (ali) ...{
        'modalities': ['text', 'audio'],
        if (!nested) 'voice': voice,
        'input_audio_transcription': {'model': 'qwen3-asr-flash-realtime'},
        'turn_detection': {'type': 'semantic_vad'},
        'audio': {
          'input': {
            'format': {'type': 'pcm', 'sample_rate': 16000},
          },
          'output': {
            if (nested) 'voice': voice,
            'format': {'type': 'pcm', 'sample_rate': 24000},
          },
        },
      } else ...{
        'type': 'realtime',
        'output_modalities': ['audio'],
        'audio': {
          'input': {
            'format': {'type': 'audio/pcm', 'rate': 24000},
            'transcription': {'model': config.stt},
            'turn_detection': {
              'type': 'semantic_vad',
              'interrupt_response': true,
              'create_response': true,
            },
          },
          'output': {
            'format': {'type': 'audio/pcm', 'rate': 24000},
            'voice': voice,
          },
        },
      },
    },
  };
}

class _SpokenTurn {
  _SpokenTurn(this.id);
  final String id;
  String? item;
  String transcript = '';
  bool audio = false;
  bool done = false;

  void completeTranscript(Map<String, Object?> response) {
    final output = response['output'];
    if (output is! List<Object?> || transcript.trim().isNotEmpty) return;
    for (final message in output) {
      if (message is! Map<String, Object?>) continue;
      if (message['role'] != 'assistant' ||
          item != null && message['id'] != item) {
        continue;
      }
      final parts = message['content'];
      if (parts is! List<Object?>) continue;
      for (final part in parts) {
        if (part case {
          'type': 'audio' || 'output_audio',
          'transcript': final String line,
        }) {
          if (line.trim().isEmpty) continue;
          transcript = line;
          return;
        }
      }
    }
  }
}

class LiveConversation extends VoiceSocket {
  LiveConversation(
    super.config,
    super.card, {
    required this.caption,
    required this.save,
    required this.onFailure,
    required this.onOpeningRejected,
    required this.onPhotoRejected,
    this.onPhotoCancelled,
    this.photoTimeout = const Duration(seconds: 60),
  });
  final void Function(String) caption;
  final Future<void> Function(String, bool) save;
  final void Function(String) onFailure;
  final void Function() onOpeningRejected, onPhotoRejected;
  final _ready = Completer<void>();
  _SpokenTurn? _turn;
  bool _quiet = true;
  bool _greetingPending = false;
  bool _speaking = false, _hasAudio = false, _muted = false;
  int _photoSeq = 0;
  String? _photoId;
  Timer? _photoTimer;
  final Duration photoTimeout;
  final void Function()? onPhotoCancelled;
  bool _photoReady = false, _photoResponse = false;

  void setMuted(bool muted) {
    if (_muted == muted) return;
    _muted = muted;
    if (muted && config.provider == VoiceProvider.ali && _photoId != null) {
      _clearPendingPhoto();
      onPhotoCancelled?.call();
    }
  }

  void _clearPendingPhoto() {
    _photoTimer?.cancel();
    _photoTimer = null;
    _photoId = null;
    _photoReady = false;
  }

  void _startPhotoTimer(String id) {
    _photoTimer?.cancel();
    _photoTimer = Timer(photoTimeout, () {
      if (closed || _photoId != id) return;
      _photoId = null;
      _photoTimer = null;
      _photoReady = false;
      _photoResponse = false;
      onPhotoRejected();
    });
  }

  Future<void> sharePhoto(
    LunaEncodedPhoto image,
    Future<void> Function() savePhoto,
  ) async {
    if (closed) return;
    final ali = config.provider == VoiceProvider.ali;
    if (ali && (!_hasAudio || _muted)) throw '请先打开麦克风';
    if (_photoId != null) throw '上一张照片还在发送';
    final id = 'luna_photo_${++_photoSeq}';
    // Keep the photo behind any earlier speech still being transcribed.
    final saved = _persist.then((_) async {
      if (closed || (ali && _muted)) return null;
      try {
        await savePhoto();
        return true;
      } catch (_) {
        return false;
      }
    });
    _persist = saved.then<void>((_) {});
    final recorded = await saved;
    if (closed) return;
    if (recorded == null) throw '请先打开麦克风';
    if (!recorded) throw '通话照片未保存';
    _photoId = id;
    _photoResponse = false;
    _quiet = false;
    _startPhotoTimer(id);
    if (ali) {
      send({
        'type': 'input_image_buffer.append',
        'event_id': id,
        'image': image.base64Data,
      });
      return;
    }
    send({
      'type': 'conversation.item.create',
      'event_id': id,
      'item': {
        'type': 'message',
        'role': 'user',
        'id': id,
        'content': [
          {
            'type': 'input_image',
            'image_url': 'data:${image.mimeType};base64,${image.base64Data}',
          },
        ],
      },
    });
  }

  void _respondToPhoto() {
    if (!_photoReady ||
        _turn != null ||
        _greetingPending ||
        _speaking ||
        closed ||
        _photoResponse) {
      return;
    }
    _photoReady = false;
    _photoResponse = true;
    send({
      'type': 'response.create',
      'event_id': 'luna_photo_reply_$_photoSeq',
    });
  }

  void greet() {
    if (closed || !_quiet || _greetingPending) return;
    _greetingPending = true;
    send({'type': 'response.create', 'event_id': 'luna_opening'});
  }

  Future<void> _persist = Future.value();
  final _inputs = <String, Completer<String>>{};
  // Keep only recent item IDs, not transcripts, even on multi-hour calls.
  final _transcribed = <String>{};
  int get rate => config.provider == VoiceProvider.ali ? 16000 : 24000;
  Future<void> connect(String context) async {
    // ignore: close_sinks - Owned by base class and closed in close().
    final socket = await open();
    socket.listen(
      (raw) {
        if (closed) return;
        try {
          handle(jsonDecode(raw as String) as Map<String, Object?>);
        } catch (_) {
          fail('实时语音响应无效');
        }
      },
      onError: (Object error) => fail('实时连接中断'),
      onDone: () => fail('实时连接已断开'),
    );
    send(liveSession(config, card, context));
    await _ready.future.timeout(const Duration(seconds: 12));
  }

  void mic(Uint8List pcm) {
    send({'type': 'input_audio_buffer.append', 'audio': base64Encode(pcm)});
    _hasAudio = true;
  }

  void fail(String error) {
    if (closed) return;
    close();
    if (!_ready.isCompleted) {
      _ready.completeError(error);
    } else {
      onFailure(error);
    }
  }

  void _record(FutureOr<String> line, bool user) {
    _persist = _persist
        .then((_) async {
          final text = (await line).trim();
          if (text.isNotEmpty) await save(text, user);
        })
        .catchError((Object _) => fail('通话记录未保存'));
  }

  void handle(Map<String, Object?> e) {
    if (closed) return;
    final turn = _turn;
    switch (e['type']) {
      case 'session.updated':
        if (!_ready.isCompleted) _ready.complete();
      case 'conversation.item.added':
      case 'conversation.item.created':
        final itemObj = e['item'];
        if (_photoId != null && itemObj is Map<String, Object?> && itemObj['id'] == _photoId) {
          _clearPendingPhoto();
          _photoReady = !_speaking;
          _quiet = false;
          _respondToPhoto();
        }
      case 'error':
        final errObj = e['error'];
        final cause = (errObj is Map<String, Object?> ? errObj['event_id'] : null) ??
            e['event_id'];
        if (cause is String && cause.startsWith('luna_photo_')) {
          if (cause == _photoId) _clearPendingPhoto();
          if (cause.startsWith('luna_photo_reply_')) _photoResponse = false;
          onPhotoRejected();
          return;
        }
        final msg = errObj is Map<String, Object?> ? errObj['message'] : null;
        final code = errObj is Map<String, Object?> ? errObj['code'] : null;
        final detail = msg is String ? msg.trim() : '';
        if (_photoId != null &&
            config.provider == VoiceProvider.ali &&
            (detail.toLowerCase().contains('image') ||
                (code is String && code.toLowerCase().contains('image')))) {
          _clearPendingPhoto();
          _photoResponse = false;
          onPhotoRejected();
          return;
        }
        if (cause == 'luna_opening') {
          _greetingPending = false;
          _quiet = false;
          onOpeningRejected();
          _respondToPhoto();
          return;
        }
        fail(
          detail.isEmpty
              ? '实时服务拒绝请求，请检查模型、音色与权限'
              : '实时服务拒绝请求：${detail.length > 300 ? detail.substring(0, 300) : detail}',
        );
      case 'input_audio_buffer.speech_started':
        _speaking = true;
        _photoReady = false;
        _photoResponse = false;
        _quiet = false;
        caption('');
        if (turn != null) _interrupt(turn);
      case 'input_audio_buffer.committed':
        _speaking = false;
        if (config.provider == VoiceProvider.ali && _photoId != null) {
          _clearPendingPhoto();
          _photoResponse = true;
        }
        _quiet = false;
        final id = e['item_id'];
        if (id is! String || id.isEmpty) return;
        if (_inputs.containsKey(id) || _transcribed.contains(id)) return;
        final input = _inputs[id] = Completer<String>();
        _record(
          input.future.timeout(
            const Duration(seconds: 30),
            onTimeout: () {
              fail('实时语音转写超时');
              return '';
            },
          ),
          true,
        );
      case 'conversation.item.input_audio_transcription.completed':
        _quiet = false;
        final text = e['transcript'] as String;
        final id = e['item_id'] as String?;
        if (id != null) {
          if (!_transcribed.add(id)) return;
          if (_transcribed.length > 48) _transcribed.remove(_transcribed.first);
        }
        final input = _inputs.remove(id);
        if (input == null) {
          _record(text, true);
        } else {
          input.complete(text);
        }
        if (_turn?.audio != true) caption(text);
      case 'conversation.item.input_audio_transcription.failed':
        fail('实时语音转写失败');
      case 'response.created':
        final lateGreeting = _greetingPending && !_quiet;
        _greetingPending = false;
        _quiet = false;
        if (lateGreeting) {
          send({'type': 'response.cancel'});
          _respondToPhoto();
          return;
        }
        if (turn != null) _interrupt(turn);
        final respObj = e['response'];
        if (respObj is! Map<String, Object?>) return;
        _turn = _SpokenTurn(respObj['id'] as String);
      case 'response.audio.delta':
      case 'response.output_audio.delta':
        if (turn == null || turn.done || turn.id != e['response_id']) return;
        final pcm = base64Decode(e['delta'] as String);
        if (pcm.isEmpty) return;
        if (pcm.length.isOdd) return fail('实时语音数据损坏');
        if (!turn.audio) {
          turn.audio = true;
          turn.item = e['item_id'] as String?;
          _audio(turn, LunaVoice.command('pcmStart', config.style(card).speed));
        }
        _audio(turn, LunaVoice.command('pcm', pcm));
      case 'response.audio_transcript.delta':
      case 'response.output_audio_transcript.delta':
        if (turn == null || turn.done || turn.id != e['response_id']) return;
        turn.transcript += e['delta'] as String;
        caption(turn.transcript);
      case 'response.audio_transcript.done':
      case 'response.output_audio_transcript.done':
        if (turn == null || turn.done || turn.id != e['response_id']) return;
        turn.transcript = e['transcript'] as String;
      case 'response.done':
        final response = e['response'];
        if (response is! Map<String, Object?> ||
            turn == null ||
            turn.done ||
            turn.id != response['id']) {
          return;
        }
        turn.done = true;
        final photo = _photoResponse;
        _photoResponse = false;
        if (response['status'] == 'cancelled') {
          _interrupt(turn);
          return;
        }
        if (response['status'] != 'completed' || !turn.audio) {
          if (photo) {
            _interrupt(turn);
            onPhotoRejected();
            return;
          }
          fail('实时语音生成失败');
          return;
        }
        turn.completeTranscript(response);
        unawaited(_finish(turn));
    }
  }

  void _audio(_SpokenTurn turn, Future<void> task) {
    task.catchError((Object _) {
      if (_turn == turn) fail('通话音频播放失败');
    });
  }

  Future<void> _finish(_SpokenTurn turn) async {
    try {
      final played = await LunaVoice.drain();
      if (closed || turn != _turn) return;
      if (!played || turn.transcript.trim().isEmpty) {
        fail('实时语音或字幕不完整');
        return;
      }
      _turn = null;
      _record(turn.transcript, false);
      _respondToPhoto();
    } catch (_) {
      if (_turn == turn) fail('通话音频播放失败');
    }
  }

  void _interrupt(_SpokenTurn turn) {
    _turn = null;
    if (!turn.audio) return;
    LunaVoice.stopPcm()
        .then((ms) {
          if (!closed &&
              config.provider == VoiceProvider.openAI &&
              turn.item != null) {
            send({
              'type': 'conversation.item.truncate',
              'item_id': turn.item,
              'content_index': 0,
              'audio_end_ms': ms,
            });
          }
        })
        .catchError((Object _) => fail('无法中断通话音频'));
  }

  @override
  void close() {
    _clearPendingPhoto();
    _photoResponse = false;
    _hasAudio = false;
    _muted = false;
    _greetingPending = false;
    _speaking = false;
    _turn = null;
    for (final item in _inputs.values) {
      item.complete('');
    }
    _inputs.clear();
    super.close();
  }
}
