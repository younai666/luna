import 'package:flutter/services.dart';

import 'package:flutter/material.dart';
import 'package:luna/src/rust/api/voice.dart';
import 'package:luna/services/luna_voice.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/screens/model_config_controls.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_surface.dart';

class VoiceModelScreen extends StatefulWidget {
  const VoiceModelScreen({super.key, required this.cardId});
  final String cardId;
  @override
  State<VoiceModelScreen> createState() => _VoiceModelScreenState();
}

class _VoiceModelScreenState extends State<VoiceModelScreen>
    with TickerProviderStateMixin {
  final scroll = ScrollController();
  final saved = LunaVoice.config.value;
  late final tone = saved?.style(widget.cardId);
  late VoiceProvider provider = saved?.provider ?? VoiceProvider.compatible;
  late String realtime = saved?.live == true ? saved!.realtime : '';
  late final fields = [
    for (final text in [
      saved?.base,
      saved?.key,
      provider == VoiceProvider.deepSeek ? '' : saved?.tts ?? provider.tts,
      provider == VoiceProvider.deepSeek ? '' : saved?.stt ?? provider.stt,
      tone?.voice ?? provider.voice,
    ])
      TextEditingController(text: text),
  ];
  late double speed = tone?.speed ?? 1;
  bool reveal = false;
  Uint8List? previewAudio;
  String? keyOrigin;
  String? origin(String base) {
    final uri = Uri.tryParse(base.trim());
    return uri != null &&
            uri.host.isNotEmpty &&
            (uri.scheme == 'http' || uri.scheme == 'https')
        ? uri.origin
        : null;
  }

  @override
  void initState() {
    super.initState();
    keyOrigin = origin(read(0));
  }

  // Each picker can reverse while the previous one is still closing.
  late final motions = {
    for (final i in [2, 3, 4, 5]) i: AnimationController(vsync: this),
  };
  late final repaint = Listenable.merge([scroll, ...motions.values]);
  int? expanded;

  void setExpanded(int? next) {
    if (expanded == next) return;
    final previous = expanded;
    expanded = next;
    for (final index in [previous, next]) {
      if (index == null) continue;
      LunaGlassMotion.settle(
        motions[index]!,
        index == next ? 1 : 0,
        reverse: index != next,
        disableAnimations: MediaQuery.disableAnimationsOf(context),
      );
    }
  }

  void toggle(int? index) {
    FocusManager.instance.primaryFocus?.unfocus();
    setState(() => setExpanded(index == expanded ? null : index));
  }

  String? busy;
  List<String> models = [];
  String read(int i) => fields[i].text.trim();
  List<String> suggestions(int i) {
    if (provider == VoiceProvider.breeze) return i == 2 ? models : const [];
    final filtered = models
        .where((id) => VoiceProvider.matches(id, synthesis: i == 2))
        .toList();
    return filtered.isNotEmpty ? filtered : models;
  }

  void addressChanged(String address) {
    previewAudio = null;
    if (read(1).isNotEmpty &&
        keyOrigin != null &&
        origin(address) != keyOrigin) {
      fields[1].clear();
    }
    final next = VoiceProvider.of(address);

    setState(() {
      setExpanded(null);
      models = [];
      if (next == provider) {
        if (!next.realtime(address).contains(realtime)) realtime = '';
        return;
      }
      provider = next;
      final restore = next == saved?.provider;
      fields[2].text = restore && next != VoiceProvider.deepSeek
          ? saved!.tts
          : next.tts;
      fields[3].text = restore && next != VoiceProvider.deepSeek
          ? saved!.stt
          : next.stt;
      fields[4].text = restore ? tone!.voice : next.voice;
      realtime = restore && next.realtime(address).contains(saved!.realtime)
          ? saved!.realtime
          : '';
    });
  }

  @override
  void dispose() {
    if (LunaVoice.playing.value?.id == 'preview') LunaVoice.stop();
    for (final c in fields) {
      c.dispose();
    }
    for (final motion in motions.values) {
      motion.dispose();
    }
    scroll.dispose();
    super.dispose();
  }

  Future<void> run(String action) async {
    if (busy != null) return;
    if (action == 'preview' && LunaVoice.activeCall != null) {
      showLunaToast(context, '通话中无法试听');
      return;
    }
    FocusScope.of(context).unfocus();
    setState(() {
      busy = action;
      setExpanded(null);
    });
    try {
      final clear = read(0).isEmpty && read(1).isEmpty && action == 'save';
      if (!clear) {
        final check = LunaRustBridge.validateEndpoint(
          protocol: ApiProtocol.openAiCompatible,
          rawBaseUrl: read(0),
        );
        if (!check.isValid) throw check.errorMessage;
        if (!check.isLoopback &&
            !check.normalizedBaseUrl.startsWith('https://')) {
          throw '语音服务需要 HTTPS';
        }
        if (read(1).isEmpty) throw '请输入 API 密钥';
        // Both tools share one origin, even if the user pasted the full TTS URL.
        if (provider == VoiceProvider.deepSeek) {
          fields[0].text = Uri.parse(check.normalizedBaseUrl).origin;
        }
      }
      if (action == 'fetch') {
        final list = await voiceModels(base: read(0), key: read(1));
        if (!mounted) return;
        models = list;
        final count = suggestions(2).length + suggestions(3).length;
        showLunaToast(
          context,
          count == 0 ? '未找到语音模型，可手动填写' : '已获取 $count 个语音模型',
        );
        return;
      }
      if (!clear &&
          (read(4).isEmpty ||
              provider != VoiceProvider.deepSeek &&
                  (read(2).isEmpty ||
                      action != 'preview' &&
                          provider.canHear &&
                          read(3).isEmpty))) {
        throw '请填写模型和音色';
      }
      final config = VoiceConfig(read(0), read(1), read(2), read(3), {
        if (provider == saved?.provider) ...?saved?.styles,
        widget.cardId: (voice: read(4), speed: speed),
      }, realtime: realtime);
      if (action == 'preview') {
        previewAudio = null;
        final audio = await config.speak(
          widget.cardId,
          '喂，听得到吗？我在这儿。',
          original: true,
        );
        if (mounted &&
            await LunaVoice.play(
              'preview',
              provider.localRate ? VoiceWave.withSpeed(audio, speed) : audio,
            ) &&
            provider.canHear) {
          previewAudio = audio;
        }
      } else if (action == 'verify') {
        final transcript = await config.recognize(previewAudio!);
        previewAudio = null;
        if (mounted) showLunaToast(context, '识别结果：$transcript');
      } else {
        await LunaVoice.save(clear ? null : config);
        if (mounted) {
          showLunaToast(context, clear ? '已清除语音配置' : '已保存');
          Navigator.of(context).pop();
        }
      }
    } catch (e) {
      if (mounted) {
        showLunaToast(
          context,
          e is String
              ? e
              : e is PlatformException && e.code == 'PLAY'
              ? '音频已合成，但设备无法播放'
              : '无法完成操作，请检查语音配置',
          isError: true,
        );
      }
    } finally {
      if (mounted) setState(() => busy = null);
    }
  }

  Widget arrow(int index) => RotationTransition(
    turns: motions[index]!.drive(Tween<double>(begin: 0, end: .5)),
    child: LunaGlyph.expand(
      color: LunaBackdropStyle.glassForegroundOf(context),
      size: 18,
    ),
  );
  Widget picker(
    int index,
    String current,
    Map<String, String> choices,
    Widget row,
    ValueChanged<String> select,
  ) {
    final open = expanded == index;
    return Column(
      children: [
        Semantics(expanded: open, child: row),
        LunaModelOptions(
          motion: motions[index]!,
          expanded: open,
          models: choices.keys.toList(),
          labels: choices,
          primaryModel: current,
          accent: LunaThemeScope.of(context).accentColor,
          onSelect: (id) => setState(() {
            select(id);
            setExpanded(null);
          }),
        ),
      ],
    );
  }

  Widget field(int i, String label, Color ink) {
    final options = i == 4
        ? provider.voices
        : <String, String>{
            if (i == 2 || i == 3)
              for (final id in suggestions(i)) id: id,
          };
    final row = Padding(
      padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 4),
      child: Row(
        children: [
          SizedBox(
            width: 83,
            child: Text(
              label,
              style: TextStyle(
                color: ink,
                fontSize: 15,
                fontWeight: FontWeight.w500,
              ),
            ),
          ),
          Expanded(
            child: TextField(
              controller: fields[i],
              onTap: () {
                if (expanded != null) setState(() => setExpanded(null));
              },
              onChanged: i == 0
                  ? addressChanged
                  : i == 1
                  ? (value) {
                      keyOrigin = origin(read(0));
                      if (previewAudio != null || models.isNotEmpty) {
                        setState(() {
                          previewAudio = null;
                          models = [];
                        });
                      }
                    }
                  : null,
              enabled: busy == null,
              obscureText: i == 1 && !reveal,
              autocorrect: false,
              enableSuggestions: false,
              keyboardType: i == 0 ? TextInputType.url : TextInputType.text,
              textAlign: TextAlign.end,
              style: TextStyle(color: ink, fontSize: 15),
              decoration: const InputDecoration(border: InputBorder.none),
            ),
          ),
          if (i == 1)
            IconButton(
              tooltip: reveal ? '隐藏密钥' : '显示密钥',
              icon: LunaGlyph.eye(obscured: !reveal, color: ink),
              onPressed: () => setState(() => reveal = !reveal),
            ),
          if (options.isNotEmpty)
            IconButton(
              tooltip: i == 4 ? '选择音色' : '选择模型',
              icon: arrow(i),
              onPressed: busy == null ? () => toggle(i) : null,
            ),
        ],
      ),
    );
    return options.isEmpty
        ? row
        : picker(i, read(i), options, row, (id) => fields[i].text = id);
  }

  Widget choice(
    int index,
    String title,
    String current,
    Map<String, String> options,
    ValueChanged<String> change,
  ) => picker(
    index,
    current,
    options,
    LunaSettingsRow(
      leading: const SizedBox.shrink(),
      title: title,
      showChevron: false,
      trailing: Flexible(
        flex: 2,
        child: Row(
          mainAxisAlignment: MainAxisAlignment.end,
          children: [
            Flexible(
              child: Text(
                options[current] ?? current,
                textAlign: TextAlign.end,
                style: TextStyle(
                  color: LunaBackdropStyle.glassForegroundOf(context),
                  fontSize: 15,
                ),
              ),
            ),
            const SizedBox(width: 12),
            arrow(index),
          ],
        ),
      ),
      onTap: busy == null ? () => toggle(index) : null,
    ),
    change,
  );
  @override
  Widget build(BuildContext context) => PopScope(
    canPop: expanded == null,
    onPopInvokedWithResult: (didPop, result) {
      if (!didPop && expanded != null) toggle(null);
    },
    child: LunaSettingsPage(
      onBackgroundTap: () {
        if (expanded != null) toggle(null);
      },
      adaptiveGlass: true,
      screenKey: const Key('luna_voice_model_screen'),
      controller: scroll,
      repaint: repaint,
      isFastTransition: () =>
          motions.values.any((motion) => motion.isAnimating),
      header: LunaGlassPageHeader(
        title: '语音模型',
        backButtonKey: const Key('luna_voice_back'),
        backRimAngleRad: -.28,
        onBack: () => Navigator.of(context).maybePop(),
        trailing: lunaSettingsSaveButton(
          key: const Key('luna_voice_save'),
          semanticsLabel: '保存语音配置',
          onTap: () => run('save'),
        ),
      ),
      buildChildren: (context) {
        final ink = LunaBackdropStyle.glassForegroundOf(context);
        return [
          LunaSurface(
            rimAngleRad: -.36,
            child: Column(
              children: [
                field(0, 'API 地址', ink),
                const LunaGlassCardDivider(),
                field(1, 'API 密钥', ink),
              ],
            ),
          ),
          if (provider != VoiceProvider.deepSeek) ...[
            const SizedBox(height: 14),
            LunaSurface(
              rimAngleRad: .32,
              child: Column(
                children: [
                  field(2, '合成模型', ink),
                  if (provider.canHear) ...[
                    const LunaGlassCardDivider(),
                    field(3, '识别模型', ink),
                  ],
                  if (provider.realtime(read(0)).isNotEmpty) ...[
                    const LunaGlassCardDivider(),
                    choice(5, '通话模型', realtime, {
                      '': '沿用文本模型',
                      for (final m in provider.realtime(read(0))) m: m,
                    }, (v) => realtime = v),
                  ],
                ],
              ),
            ),
          ],
          const SizedBox(height: 14),
          LunaSurface(
            child: Column(
              children: [
                if (provider == VoiceProvider.deepSeek)
                  choice(
                    4,
                    '角色音色',
                    read(4),
                    provider.voices,
                    (v) => fields[4].text = v,
                  )
                else
                  field(
                    4,
                    provider == VoiceProvider.breeze ? '音色 ID' : '角色音色',
                    ink,
                  ),
                const LunaGlassCardDivider(),
                Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 18,
                    vertical: 5,
                  ),
                  child: Row(
                    children: [
                      Text(
                        '语速',
                        style: TextStyle(
                          color: ink,
                          fontSize: 15,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                      Expanded(
                        child: SliderTheme(
                          data: SliderTheme.of(context).copyWith(
                            tickMarkShape: SliderTickMarkShape.noTickMark,
                          ),
                          child: Slider(
                            value: speed,
                            min: .5,
                            max: 2,
                            divisions: 30,
                            activeColor: LunaThemeScope.of(context).accentColor,
                            onChanged: busy == null
                                ? (v) => setState(() => speed = v)
                                : null,
                          ),
                        ),
                      ),
                      Text(
                        '${speed.toStringAsFixed(2)}×',
                        style: TextStyle(color: ink),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
          const SizedBox(height: 16),
          LunaModelNetworkActions(
            fetchKey: Key(
              previewAudio == null ? 'luna_voice_fetch' : 'luna_voice_verify',
            ),
            testKey: const Key('luna_voice_preview'),
            fetching: busy == 'fetch' || busy == 'verify',
            testing: busy == 'preview',
            preview: true,
            showFetch: provider.catalog || previewAudio != null,
            verifySpeech: previewAudio != null,
            onFetch: busy == null
                ? () => run(previewAudio == null ? 'fetch' : 'verify')
                : null,
            onTest: busy == null ? () => run('preview') : null,
          ),
        ];
      },
    ),
  );
}
