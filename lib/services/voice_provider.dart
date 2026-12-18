// Match exact service origins. Custom domains remain editable compatible endpoints.
enum VoiceProvider {
  compatible('tts-1', 'whisper-1', 'alloy'),
  openAI('gpt-4o-mini-tts', 'gpt-4o-mini-transcribe', 'alloy'),
  deepSeek('', '', 'stella'),
  silicon(
    'FunAudioLLM/CosyVoice2-0.5B',
    'FunAudioLLM/SenseVoiceSmall',
    'claire',
  ),
  ali('qwen3-tts-flash', 'qwen3-asr-flash', 'Serena'),
  volcano(
    'seed-tts-2.0',
    'volc.bigasr.auc_turbo',
    'zh_female_vv_uranus_bigtts',
  ),
  miniMax('speech-2.8-hd', '', 'female-shaonv'),
  eleven('eleven_multilingual_v2', 'scribe_v1', 'EXAVITQu4vr4xnSDxMaL'),
  breeze('breeze-tts-2', '', '');

  const VoiceProvider(this.tts, this.stt, this.voice);
  final String tts, stt, voice;
  static VoiceProvider of(String base) =>
      switch (Uri.tryParse(base.trim())?.host) {
        'api.deepseek.com' => deepSeek,
        'api.breeze.blue' => breeze,
        'api.openai.com' => openAI,
        'api.siliconflow.cn' || 'api.siliconflow.com' => silicon,
        'api.minimaxi.com' || 'api.minimax.io' => miniMax,
        'api.elevenlabs.io' => eleven,
        'openspeech.bytedance.com' => volcano,
        'dashscope.aliyuncs.com' || 'dashscope-intl.aliyuncs.com' => ali,
        final String h when h.endsWith('.maas.aliyuncs.com') => ali,
        _ => compatible,
      };
  bool get catalog =>
      this == compatible || this == openAI || this == silicon || this == breeze;
  bool get canHear => this != miniMax && this != breeze;
  bool get localRate =>
      this == deepSeek || this == ali || this == eleven || this == breeze;
  List<String> realtime(String base) => switch (this) {
    openAI => ['gpt-realtime', 'gpt-realtime-mini'],
    ali => [
      if (Uri.tryParse(base)?.host.endsWith('.maas.aliyuncs.com') == true)
        'qwen3.8-omni-flash-realtime',
      'qwen3.5-omni-flash-realtime',
    ],
    _ => const [],
  };
  Map<String, String> get voices => switch (this) {
    deepSeek => {'stella': '海星', 'tide': '暗潮'},
    silicon => {
      for (final name in [
        'claire',
        'anna',
        'bella',
        'diana',
        'alex',
        'benjamin',
        'charles',
        'david',
      ])
        name: name,
    },
    openAI => {
      for (final name in [
        'alloy',
        'ash',
        'coral',
        'echo',
        'sage',
        'shimmer',
        'marin',
        'cedar',
      ])
        name: name,
    },
    ali => {'Evan': 'Evan', 'Maia': 'Maia', 'Serena': 'Serena', 'Momo': 'Momo'},
    _ => const {},
  };
  String voiceId(String name, String model) =>
      this == silicon && model == tts && !name.contains(':')
      ? '$model:$name'
      : name;
  static bool matches(String id, {required bool synthesis}) {
    final name = id.toLowerCase();
    if (name.contains('realtime')) return false;
    return (synthesis
            ? RegExp(
                'tts|cosyvoice|fish-speech|speech-[0-9]|text-to-speech|bark|chatterbox',
              )
            : RegExp(
                'asr|whisper|sensevoice|transcrib|speech-to-text|scribe|paraformer|distil-whisper',
              ))
        .hasMatch(name);
  }
}
