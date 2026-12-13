import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_voice.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/widgets/luna_cute_controls.dart';

class VoiceHold extends StatefulWidget {
  const VoiceHold({super.key, required this.submit, required this.ink});
  final VoiceSubmit? submit;
  final Color ink;
  @override
  State<VoiceHold> createState() => _VoiceHoldState();
}

class _VoiceHoldState extends State<VoiceHold> {
  late final StreamSubscription<MethodCall> subscription;
  final levels = List.filled(14, 0.0, growable: true);
  int? pointer;
  Offset origin = Offset.zero;
  bool recording = false, busy = false, cancel = false, preview = false;
  Uint8List? pending;
  String? transcript;
  @override
  void initState() {
    super.initState();
    subscription = LunaVoice.events.stream.listen((event) {
      if (!recording) return;
      switch (event.method) {
        case 'level':
          setState(() {
            levels.removeAt(0);
            levels.add(event.arguments as double);
          });
        case 'cancel':
        case 'recordError':
          setState(() {
            recording = false;
            pointer = null;
          });
          if (mounted && event.method == 'recordError') {
            showLunaToast(context, '录音中断', isError: true);
          }
        case 'limit':
          setState(() {
            recording = false;
            pointer = null;
            pending = cancel ? null : event.arguments as Uint8List?;
          });
      }
    });
  }

  @override
  void didUpdateWidget(VoiceHold oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.submit == null && oldWidget.submit != null) {
      pointer = null;
      if (recording) {
        recording = false;
        LunaVoice.finish();
      }
      if (LunaVoice.playing.value?.id == 'draft') LunaVoice.stop();
    }
  }

  @override
  void dispose() {
    subscription.cancel();
    pointer = null;
    if (recording) LunaVoice.finish();
    if (LunaVoice.playing.value?.id == 'draft') LunaVoice.stop();
    super.dispose();
  }

  Future<void> down(PointerDownEvent event) async {
    if (pointer != null || busy || widget.submit == null) return;
    if (LunaVoice.activeCall != null) {
      showLunaToast(context, '通话中无法录音');
      return;
    }
    pointer = event.pointer;
    origin = event.position;
    cancel = preview = false;
    busy = true;
    try {
      if (!await LunaVoice.permission()) throw '请允许使用麦克风';
      if (!mounted || pointer == null) return;
      await LunaVoice.command('record');
      if (!mounted || pointer == null) {
        await LunaVoice.finish();
        return;
      }
      HapticFeedback.lightImpact();
      setState(() {
        recording = true;
        levels.fillRange(0, levels.length, 0);
      });
    } catch (e) {
      pointer = null;
      if (mounted) {
        showLunaToast(context, e is String ? e : '无法开始录音', isError: true);
      }
    } finally {
      busy = false;
    }
  }

  void move(PointerMoveEvent event) {
    if (event.pointer != pointer) return;
    final delta = event.position - origin;
    final discard = delta.dy < -50, listen = !discard && delta.dx < -54;
    if (cancel != discard || preview != listen) {
      HapticFeedback.selectionClick();
      setState(() {
        cancel = discard;
        preview = listen;
      });
    }
  }

  Future<void> up(PointerEvent event) async {
    if (event.pointer != pointer) return;
    pointer = null;
    if (!recording) return;
    setState(() {
      recording = false;
      busy = true;
    });
    try {
      final audio = await LunaVoice.finish();
      if (!mounted || cancel || event is PointerCancelEvent) return;
      if (audio == null) {
        showLunaToast(context, '说话时间太短');
        return;
      }
      pending = audio;
      if (!preview) await send();
    } catch (_) {
      if (mounted) showLunaToast(context, '录音失败', isError: true);
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  Future<void> send() async {
    final audio = pending!;
    setState(() => busy = true);
    try {
      if (LunaVoice.playing.value?.id == 'draft') await LunaVoice.stop();
      final config = LunaVoice.config.value;
      if (config == null) throw '请先在模型中配置语音模型';
      transcript ??= await config.recognize(audio);
      if (!mounted || widget.submit == null) return;
      if (!await widget.submit!(transcript!, audio)) throw '语音未发送';
      pending = null;
      transcript = null;
    } catch (e) {
      if (mounted) {
        showLunaToast(context, e is String ? e : '语音未发送，请重试', isError: true);
      }
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final ink = widget.ink;
    if (busy && !recording) {
      return Center(
        child: SizedBox.square(
          dimension: 18,
          child: CircularProgressIndicator(strokeWidth: 2, color: ink),
        ),
      );
    }
    if (pending != null) {
      return FittedBox(
        fit: BoxFit.scaleDown,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            IconButton(
              tooltip: '丢弃',
              onPressed: () {
                if (LunaVoice.playing.value?.id == 'draft') LunaVoice.stop();
                setState(() {
                  pending = null;
                  transcript = null;
                });
              },
              icon: LunaGlyph.close(color: ink),
            ),
            _PlayButton(id: 'draft', ink: ink, load: () async => pending!),
            TextButton(
              onPressed: send,
              child: Text('发送', style: TextStyle(color: ink)),
            ),
          ],
        ),
      );
    }
    return Listener(
      behavior: HitTestBehavior.opaque,
      onPointerDown: down,
      onPointerMove: move,
      onPointerUp: up,
      onPointerCancel: up,
      child: AnimatedScale(
        scale: recording ? .95 : 1,
        duration: MediaQuery.disableAnimationsOf(context)
            ? Duration.zero
            : const Duration(milliseconds: 140),
        child: Center(
          child: AnimatedSwitcher(
            duration: MediaQuery.disableAnimationsOf(context)
                ? Duration.zero
                : const Duration(milliseconds: 130),
            child: recording && !cancel && !preview
                ? Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      _Wave(levels, ink, 1),
                      FittedBox(
                        child: Text(
                          '上滑取消 · 左滑试听',
                          style: TextStyle(fontSize: 12, color: ink),
                        ),
                      ),
                    ],
                  )
                : Text(
                    recording ? (cancel ? '松开取消' : '松开试听') : '按住说话',
                    style: TextStyle(
                      fontSize: 16,
                      fontWeight: FontWeight.w600,
                      color: recording && cancel
                          ? Theme.of(context).colorScheme.error
                          : ink,
                    ),
                  ),
          ),
        ),
      ),
    );
  }
}

class _PlayButton extends StatelessWidget {
  const _PlayButton({
    required this.id,
    required this.ink,
    required this.load,
    this.wave,
  });
  final String id;
  final Color ink;
  final Future<Uint8List> Function() load;
  final VoiceWave? wave;
  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: LunaVoice.playing,
    builder: (context, item, _) {
      final active = item?.id == id;
      return Semantics(
        button: true,
        label: active ? '停止播放' : '播放语音',
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: () async {
            try {
              if (active) {
                await LunaVoice.stop();
              } else {
                await LunaVoice.playClip(id, () async {
                  final bytes = await load();
                  if (!context.mounted) throw '播放已取消';
                  return bytes;
                });
              }
            } catch (e) {
              if (context.mounted) {
                showLunaToast(
                  context,
                  e is String ? e : '无法播放语音',
                  isError: true,
                );
              }
            }
          },
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              LunaGlyph.fromGlyph(
                active ? LunaGlyphs.stop : LunaGlyphs.play,
                filled: true,
                color: ink,
                size: 25,
              ),
              if (wave case final w?) ...[
                Flexible(
                  child: _Wave(w.peaks, ink, active ? item!.progress : 0),
                ),
                const SizedBox(width: 6),
                Text(
                  '${w.seconds}″',
                  style: TextStyle(color: ink, fontSize: 14),
                ),
              ] else
                Padding(
                  padding: const EdgeInsets.all(8),
                  child: Text(
                    active ? '停止' : '试听',
                    style: TextStyle(color: ink),
                  ),
                ),
            ],
          ),
        ),
      );
    },
  );
}

class _Wave extends StatelessWidget {
  const _Wave(this.peaks, this.color, this.progress);
  final List<double> peaks;
  final Color color;
  final double progress;
  @override
  Widget build(BuildContext context) => FittedBox(
    fit: BoxFit.scaleDown,
    child: SizedBox(
      height: 22,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          for (int i = 0; i < peaks.length; i++)
            Container(
              width: 2.6,
              height: math.max(3, 20 * peaks[i]),
              margin: const EdgeInsets.symmetric(horizontal: 1),
              decoration: BoxDecoration(
                color: color.withValues(
                  alpha: i < peaks.length * progress ? 1 : .48,
                ),
                borderRadius: BorderRadius.circular(2),
              ),
            ),
        ],
      ),
    ),
  );
}

class VoiceBubble extends StatefulWidget {
  const VoiceBubble({
    super.key,
    required this.path,
    required this.text,
    required this.style,
  });
  final String path, text;
  final TextStyle style;
  @override
  State<VoiceBubble> createState() => _VoiceBubbleState();
}

class _VoiceBubbleState extends State<VoiceBubble> {
  bool expanded = false;
  Future<Uint8List> load() async =>
      (await LunaChatStorage.voiceFile(widget.path)).readAsBytes();
  late final wave = load().then(VoiceWave.parse);
  @override
  Widget build(BuildContext context) {
    final ink = widget.style.color!;
    return FutureBuilder(
      future: wave,
      builder: (context, snapshot) {
        if (snapshot.hasError) {
          return Text('语音不可用 · ${widget.text}', style: widget.style);
        }
        return AnimatedSize(
          duration: MediaQuery.disableAnimationsOf(context)
              ? Duration.zero
              : const Duration(milliseconds: 190),
          curve: Curves.easeOutCubic,
          alignment: Alignment.topLeft,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  if (snapshot.data case final data?)
                    Flexible(
                      child: _PlayButton(
                        id: widget.path,
                        ink: ink,
                        load: load,
                        wave: data,
                      ),
                    )
                  else
                    const SizedBox(width: 100),
                  Semantics(
                    label: expanded ? '收起文字' : '转文字',
                    button: true,
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onTap: () => setState(() => expanded = !expanded),
                      child: Padding(
                        padding: const EdgeInsets.fromLTRB(12, 6, 0, 6),
                        child: LunaGlyph.fromGlyph(
                          expanded
                              ? LunaGlyphs.expandOpen
                              : LunaGlyphs.captions,
                          size: 18,
                          color: ink,
                        ),
                      ),
                    ),
                  ),
                ],
              ),
              if (expanded)
                Padding(
                  padding: const EdgeInsets.only(top: 6),
                  child: Text(widget.text, style: widget.style),
                ),
            ],
          ),
        );
      },
    );
  }
}
