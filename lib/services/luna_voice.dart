import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_secure_vault.dart';
import 'package:luna/src/rust/api/voice.dart' as api;

import 'voice_provider.dart';
export 'voice_provider.dart';

typedef VoiceStyle = ({String voice, double speed});
typedef VoiceSubmit = Future<bool> Function(String text, Uint8List wav);

String callDuration(Duration elapsed) {
  String pair(int n) => n.toString().padLeft(2, '0');
  final time =
      '${pair(elapsed.inMinutes % 60)}:${pair(elapsed.inSeconds % 60)}';
  return elapsed.inHours == 0 ? time : '${pair(elapsed.inHours)}:$time';
}

class VoiceConfig {
  const VoiceConfig(
    this.base,
    this.key,
    this.tts,
    this.stt,
    this.styles, {
    this.realtime = '',
  });
  final String base, key, tts, stt, realtime;
  VoiceProvider get provider => VoiceProvider.of(base);
  bool get live =>
      realtime.isNotEmpty && provider.realtime(base).contains(realtime);
  String get label => provider == VoiceProvider.deepSeek ? 'DeepSeek' : tts;
  final Map<String, VoiceStyle> styles;
  VoiceStyle style(String card) {
    final tone = styles[card];
    if (tone != null &&
        (provider != VoiceProvider.deepSeek ||
            provider.voices.containsKey(tone.voice))) {
      return tone;
    }
    return (voice: provider.voice, speed: tone?.speed ?? 1.0);
  }

  Future<Uint8List> speak(
    String card,
    String text, {
    bool original = false,
  }) async {
    final tone = style(card);
    final bytes = await api.synthesizeVoice(
      base: base,
      key: key,
      model: tts,
      voice: provider.voiceId(tone.voice, tts),
      speed: tone.speed,
      text: text,
    );
    return !original && provider.localRate
        ? VoiceWave.withSpeed(bytes, tone.speed)
        : bytes;
  }

  Future<String> recognize(Uint8List bytes) =>
      api.transcribeVoice(base: base, key: key, model: stt, audio: bytes);
  String encode() => jsonEncode({
    'base': base,
    'key': key,
    'tts': tts,
    'stt': stt,
    if (live) 'realtime': realtime,
    'styles': {
      for (final e in styles.entries) e.key: [e.value.voice, e.value.speed],
    },
  });
  factory VoiceConfig.decode(String value) {
    final data = jsonDecode(value) as Map<String, dynamic>;
    final styles = data['styles'] as Map<String, dynamic>;
    final base = data['base'] as String;
    final provider = VoiceProvider.of(base);
    // Older releases saved the generic defaults for Breeze. Never replace a custom ID.
    final breeze = provider == VoiceProvider.breeze;
    return VoiceConfig(
      base,
      data['key'] as String,
      breeze && data['tts'] == VoiceProvider.compatible.tts
          ? provider.tts
          : data['tts'] as String,
      breeze ? '' : data['stt'] as String,
      {
        for (final e in styles.entries)
          e.key: switch (e.value) {
            final List<Object?> pair when pair.length >= 2 => (
              voice: breeze && pair[0] == VoiceProvider.compatible.voice
                  ? ''
                  : pair[0] as String,
              speed: (pair[1] as num).toDouble(),
            ),
            _ => throw const FormatException('Invalid voice style entry'),
          },
      },
      realtime: data['realtime'] as String? ?? '',
    );
  }
}

class LunaVoice {
  static String? activeCall;
  static final config = ValueNotifier<VoiceConfig?>(null);
  static const _audio = MethodChannel('com.luna.luna/voice');
  static final events = StreamController<MethodCall>.broadcast(sync: true);
  static final playing = ValueNotifier<({String id, double progress})?>(null);
  static int _play = 0, _load = 0;
  static Future<void> restore() async {
    _audio.setMethodCallHandler((event) async {
      if (event.method == 'progress') {
        final item = playing.value;
        if (item != null) {
          playing.value = (
            id: item.id,
            progress: (event.arguments as double).clamp(0, 1),
          );
        }
      } else {
        events.add(event);
      }
    });
    try {
      final slot = await LunaSecureVault.loadSlot('voice');
      final saved = slot?.value;
      config.value = saved == null || saved == '{}'
          ? null
          : VoiceConfig.decode(saved);
      await api.setVoiceAvailable(available: config.value != null);
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.vaultFailed);
    }
  }

  static Future<void> save(VoiceConfig? next) async {
    await LunaSecureVault.saveSlot('voice', next?.encode() ?? '{}');
    await api.setVoiceAvailable(available: next != null);
    config.value = next;
  }

  static Future<bool> permission({bool call = false}) async =>
      await _audio.invokeMethod<bool>('permission', call) == true;
  static Future<bool> beginCall({
    required int rate,
    required String name,
    required String? avatar,
  }) async =>
      await _audio.invokeMethod<bool>('call', {
        'rate': rate,
        'name': name,
        'avatar': avatar,
      }) ==
      true;
  static Future<void> command(String name, [Object? arg]) =>
      _audio.invokeMethod<void>(name, arg);
  static Future<bool> drain() async =>
      await _audio.invokeMethod<bool>('pcmDrain') == true;
  static Future<int> stopPcm() async =>
      await _audio.invokeMethod<int>('pcmStop') ?? 0;
  static Future<Uint8List?> finish() =>
      _audio.invokeMethod<Uint8List>('finish');
  static Future<void> stop() async {
    ++_load;
    ++_play;
    playing.value = null;
    await command('stop');
  }

  // Reserve playback before disk I/O: an older read must not replace a newer tap.
  static Future<bool> playClip(
    String id,
    Future<Uint8List> Function() load,
  ) async {
    if (activeCall != null) throw '通话中无法播放其他语音';
    final token = ++_load;
    final bytes = await load();
    if (token != _load || activeCall != null) return false;
    return play(id, bytes);
  }

  static Future<bool> play(String id, Uint8List bytes) async {
    if (activeCall != null && activeCall != id) throw '通话中无法播放其他语音';
    ++_load;
    final token = ++_play;
    playing.value = (id: id, progress: 0.0);
    try {
      return await _audio.invokeMethod<bool>('play', {
            'wav': bytes,
            'speed': VoiceWave.playbackSpeed(bytes),
          }) ==
          true;
    } finally {
      if (token == _play) playing.value = null;
    }
  }

  static Future<Uint8List?> synthesize(String card, String text) async {
    try {
      final provider = config.value;
      if (provider == null) throw StateError('未配置语音模型');
      return await provider.speak(card, text);
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.voiceFailed);
      return null;
    }
  }

  static Future<String?> render(
    String owner,
    String id,
    String card,
    String text, {
    required bool Function() current,
  }) async {
    final path = LunaChatStorage.voicePath(owner, id);
    try {
      if (await (await LunaChatStorage.voiceFile(path)).exists()) return path;
      if (!current()) return null;
      final bytes = await synthesize(card, text);
      if (bytes == null || !current()) return null;
      await LunaChatStorage.saveVoice(path, bytes);
      return path;
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      return null;
    }
  }
}

/// PCM WAV may include LIST/JUNK chunks or an unbounded streaming data length.
class VoiceWave {
  VoiceWave(this.seconds, this.peaks);
  final int seconds;
  final List<double> peaks;
  // An optional RIFF chunk stores the original performance rate with each clip.
  // ASR uses original recordings; standard WAV players ignore unknown tags.
  static Uint8List withSpeed(Uint8List wav, double speed) {
    if (speed == 1) return wav;
    if (wav.length < 44 || speed < .5 || speed > 2) {
      throw const FormatException('无效语音');
    }
    final bytes = Uint8List(wav.length + 12)
      ..setRange(0, 12, wav)
      ..setAll(12, 'LUNA'.codeUnits)
      ..setAll(24, Uint8List.sublistView(wav, 12));
    ByteData.sublistView(bytes)
      ..setUint32(4, bytes.length - 8, Endian.little)
      ..setUint32(16, 4, Endian.little)
      ..setFloat32(20, speed, Endian.little);
    return bytes;
  }

  static double playbackSpeed(Uint8List bytes) {
    if (bytes.length < 56) return 1;
    final data = ByteData.sublistView(bytes);
    if (data.getUint32(12) != 0x4c554e41 ||
        data.getUint32(16, Endian.little) != 4) {
      return 1;
    }
    final speed = data.getFloat32(20, Endian.little);
    return speed >= .5 && speed <= 2 ? speed : 1;
  }

  static VoiceWave parse(Uint8List bytes) {
    final view = ByteData.sublistView(bytes);
    int u32(int offset) => view.getUint32(offset, Endian.little);
    int u16(int offset) => view.getUint16(offset, Endian.little);
    int rate = 0;
    if (bytes.length >= 44 && u32(0) == 0x46464952 && u32(8) == 0x45564157) {
      for (int i = 12; i + 8 <= bytes.length;) {
        final tag = u32(i), size = u32(i + 4);
        i += 8;
        if (tag == 0x20746d66 &&
            size >= 16 &&
            i + 16 <= bytes.length &&
            u16(i) == 1 &&
            u16(i + 14) == 16) {
          rate = u32(i + 8);
        }
        if (tag == 0x61746164 && rate > 0) {
          final count = min(bytes.length - i, size) ~/ 2;
          if (count == 0) break;
          final seconds = max(
            1,
            (2 * count / rate / playbackSpeed(bytes)).round(),
          );
          final peaks = List.filled(min(38, 12 + seconds * 2), 0.0);
          for (int j = 0; j < count; j += max(1, count ~/ 5000)) {
            final k = j * peaks.length ~/ count;
            peaks[k] = max(
              peaks[k],
              view.getInt16(i + j * 2, Endian.little).abs() / 32768,
            );
          }
          final peak = peaks.fold(.001, max<double>);
          return VoiceWave(seconds, peaks.map((h) => sqrt(h / peak)).toList());
        }
        i += size + size % 2;
      }
    }
    throw const FormatException('无法读取波形');
  }
}
