import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:luna/theme/luna_prism.dart' show Glyph;
import 'package:flutter/services.dart';
import 'package:luna/services/luna_voice.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/services/voice_socket.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/luna_chat_engine.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/chat_completion/call.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_page_route.dart';

/// The session lives above the navigator. Popping its page only changes presentation.
class VoiceCallLayer extends StatefulWidget {
  const VoiceCallLayer({super.key, required this.child});
  final Widget child;

  static void dial(BuildContext context, LunaChatEngine engine, String card) {
    final layer = context.findAncestorStateOfType<_VoiceCallLayerState>()!;
    if (layer.session != null) {
      layer.expand();
      return;
    }
    layer.navigator = Navigator.of(context, rootNavigator: true);
    final call = _Call(
      engine,
      card,
      layer.finish,
      layer.expand,
      userInitiated: true,
    );
    layer.session = call;
    layer.expand();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!call.ended) call.start();
    });
  }

  @override
  State<VoiceCallLayer> createState() => _VoiceCallLayerState();
}

class _VoiceCallLayerState extends State<VoiceCallLayer> {
  _Call? session;
  late NavigatorState navigator;
  Route<void>? page;
  Offset? position;
  Offset dragOrigin = Offset.zero;

  Future<void> expand() async {
    final call = session;
    if (call == null || page != null) return;
    FocusManager.instance.primaryFocus?.unfocus();
    final route = LunaGlassPageRoute<void>(
      builder: (context) => ListenableBuilder(
        listenable: call,
        builder: (context, _) => call.screen(context),
      ),
    );
    setState(() => page = route);
    await navigator.push(route);
    if (!mounted || page != route) return;
    setState(() => page = null);
    if (!call.connected) call.hangup();
  }

  void finish() {
    final route = page;
    setState(() {
      session = null;
      page = null;
      position = null;
    });
    if (route?.isCurrent == true) {
      navigator.pop();
    } else if (route != null && route.isActive) {
      navigator.removeRoute(route);
    }
  }

  @override
  void dispose() {
    session?.shutdown();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final call = session;
    return Stack(
      fit: StackFit.expand,
      children: [
        widget.child,
        if (call != null && page == null)
          SafeArea(
            minimum: const EdgeInsets.all(12),
            child: Padding(
              padding: EdgeInsets.only(
                bottom: MediaQuery.viewInsetsOf(context).bottom,
              ),
              child: LayoutBuilder(
                builder: (_, bounds) => floating(call, bounds),
              ),
            ),
          ),
      ],
    );
  }

  Widget floating(_Call call, BoxConstraints bounds) {
    const size = 82.0;
    final right = math.max(0.0, bounds.maxWidth - size);
    final bottom = math.max(0.0, bounds.maxHeight - size);
    final origin = position ?? Offset(right, 60);
    final point = Offset(origin.dx.clamp(0, right), origin.dy.clamp(0, bottom));
    final tile = LunaSurface(
      borderRadius: 25,
      semanticsLabel: '返回语音通话',
      onTap: expand,
      shadows: const [
        BoxShadow(
          color: Color(0x26000000),
          blurRadius: 14,
          offset: Offset(0, 4),
        ),
      ],
      child: SizedBox.square(
        key: const Key('luna_mini_call'),
        dimension: size,
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            call.avatar(44),
            const SizedBox(height: 4),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 6),
              child: FittedBox(
                fit: BoxFit.scaleDown,
                child: ListenableBuilder(
                  listenable: call,
                  builder: (context, _) => Text(
                    callDuration(call.clock.elapsed),
                    style: Theme.of(context).textTheme.labelMedium!.copyWith(
                      fontFeatures: const [FontFeature.tabularFigures()],
                    ),
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
    return Stack(
      children: [
        Positioned(
          left: point.dx,
          top: point.dy,
          child: GestureDetector(
            onPanStart: (event) => dragOrigin = event.globalPosition - point,
            onPanUpdate: (event) =>
                setState(() => position = event.globalPosition - dragOrigin),
            child: tile,
          ),
        ),
      ],
    );
  }
}

class _Call extends ChangeNotifier {
  _Call(
    this.engine,
    this.card,
    this.onEnd,
    this.expand, {
    required this.userInitiated,
  }) {
    LunaVoice.activeCall = call;
    subscription = LunaVoice.events.stream.listen(event);
  }
  final LunaChatEngine engine;
  final String card;
  final bool userInitiated;
  final VoidCallback onEnd, expand;
  void warn(String message) => engine.onToast?.call(message, isError: true);
  final call = 'call_${DateTime.now().microsecondsSinceEpoch}';
  final clock = Stopwatch();
  late final StreamSubscription<MethodCall> subscription;
  late final VoiceConfig config = LunaVoice.config.value!;
  Timer? timer, answerTimer;
  bool opening = false, canOverlay = false;
  bool ended = false,
      muted = false,
      speaker = false,
      captions = false,
      connected = false;
  int revision = 0;
  int? request;
  LiveConversation? live;
  DeepSeekSpeech? speech;
  bool overlapping = false, speaking = false, sharing = false;
  final pendingPhotos = <String, LunaEncodedPhoto>{};
  void caption(String text) {
    if (!ended) {
      subtitle = text;
      status = '';
      notifyListeners();
    }
  }

  void fail(String error) {
    if (ended) return;
    warn(error);
    hangup();
  }

  String status = '正在连接', subtitle = '';
  Future<void> recognition = Future.value();
  Future<void> start() async {
    try {
      if (!await LunaVoice.permission(call: true)) throw '请允许使用麦克风';
      if (ended) return;
      if (config.live) {
        final history = engine.callHistory(card, call);
        final instructions = await realtimeCallContext(
          cardId: card,
          conversationId: engine.conversationForCard(card)?.id,
          messages: history.turns,
          retainedStart: history.start,
          localTime: LunaRustBridge.formatDeviceLocalTime(DateTime.now()),
        );
        if (ended) return;
        live = LiveConversation(
          config,
          card,
          caption: caption,
          save: (text, user) =>
              engine.appendCallLine(card, call, text, user: user),
          onFailure: fail,
          onPhotoRejected: () => warn('实时服务未能处理这张照片'),
          onOpeningRejected: () {
            status = '请先开口';
            notifyListeners();
          },
        );
        await live!.connect(instructions);
        if (ended) return;
      }
      canOverlay = await LunaVoice.beginCall(
        rate: live?.rate ?? 0,
        name: LunaRustBridge.displayNameFor(card),
        avatar: LunaRustBridge.characterCard(card)?.avatarPath,
      );
      if (ended) return;
      clock.start();
      connected = true;
      status = '';
      notifyListeners();
      // Leave room for the caller to speak first. Restoring the page never re-arms this.
      if (revision == 0) {
        answerTimer = Timer(const Duration(milliseconds: 750), () {
          if (live case final session?) {
            session.greet();
          } else {
            unawaited(answer(revision, greet: true));
          }
        });
      }
      timer = Timer.periodic(const Duration(seconds: 1), (_) {
        notifyListeners();
      });
    } catch (e) {
      if (!ended) {
        warn(
          e is String
              ? e
              : e is PlatformException && e.code == 'NOTIFICATIONS'
              ? '请开启 Luna 的语音通话通知'
              : live != null && e is! PlatformException
              ? '无法连接实时语音服务'
              : '无法通话，请检查麦克风和通知权限',
        );
        hangup();
      }
    }
  }

  void interrupt() {
    opening = false;
    revision++;
    speech?.close();
    speech = null;
    if (!ended) unawaited(LunaVoice.stop());
    LunaRustBridge.cancelRequest(request);
    request = null;
  }

  void event(MethodCall e) {
    if (ended) return;
    switch (e.method) {
      case 'overlay':
        canOverlay = e.arguments == true;
        notifyListeners();
      case 'expand':
        if (connected) expand();
      case 'ended':
        hangup(native: true);
      case 'mic':
        if (!muted) live?.mic(e.arguments as Uint8List);
      case 'candidate':
        if (muted) return;
        speaking = true;
        answerTimer?.cancel();
        overlapping = request != null && !opening;
        if (!overlapping) {
          if (opening) {
            interrupt();
            subtitle = '';
          } else {
            revision++;
          }
          status = '正在听';
          notifyListeners();
        }
      case 'speech':
        if (muted) return;
        speaking = true;
        answerTimer?.cancel();
        interrupt();
        status = '正在听';
        subtitle = '';
        notifyListeners();
      case 'brief':
      case 'utterance':
        if (muted) return;
        speaking = false;
        answerTimer?.cancel();
        if (opening) interrupt();
        final token = revision;
        final brief = e.method == 'brief';
        final duringReply = brief && overlapping;
        recognition = recognition.then(
          (_) => hear(token, e.arguments as Uint8List, duringReply),
        );
    }
  }

  bool current(int token) => !ended && token == revision;
  // Preserve spoken order even if another utterance starts during transcription.
  Future<void> hear(int token, Uint8List bytes, bool duringReply) async {
    if (ended) return;
    if (current(token) && !duringReply) {
      status = '识别中';
      notifyListeners();
    }
    try {
      final text = await config.recognize(bytes);
      if (ended) return;
      final listening =
          duringReply &&
          RegExp(
            r'^(嗯+|唔+|哦+|啊+|对+|是的|然后呢|m+h+m+|uh-huh)[。！？，,.!?…]*$',
            caseSensitive: false,
          ).hasMatch(text.trim());
      if (duringReply && !listening && current(token)) {
        interrupt();
        token = revision;
      }
      await engine.appendCallLine(card, call, text, user: true);
      if (listening) return;
      if (!current(token)) return;
      subtitle = text;
      status = '';
      notifyListeners();
      unawaited(answer(token));
    } catch (e) {
      if (current(token) && (!duringReply || e is StateError)) {
        status = e is StateError
            ? '通话记录未保存'
            : e is String
            ? e
            : '没听清，请再说一遍';
        if (pendingPhotos.isNotEmpty && e is! StateError) schedulePhotoAnswer();
        notifyListeners();
      }
    }
  }

  Future<void> sharePhoto(BuildContext context) async {
    if (sharing || ended) return;
    final box = context.findRenderObject()! as RenderBox;
    sharing = true;
    try {
      final capture = await showLunaFluidContextMenu<bool>(
        context,
        anchor: box.localToGlobal(Offset.zero) & box.size,
        maxWidth: 160,
        actions: [
          LunaFluidMenuAction(
            value: false,
            label: '相册',
            icon: (color) => LunaGlyph.album(color: color, size: 20),
          ),
          LunaFluidMenuAction(
            value: true,
            label: '拍照',
            icon: (color) => LunaGlyph.camera(color: color, size: 20),
          ),
        ],
      );
      if (capture == null || ended) return;
      final photo = capture
          ? await LunaPhotoPicker.capturePhoto()
          : await LunaPhotoPicker.pickPhoto(requireGalleryPermission: true);
      if (photo == null || ended) return;
      final session = live;
      final frame = await LunaPhotoPicker.encodePhotoForVision(
        photo,
        compactJpeg: session != null && config.provider == VoiceProvider.ali,
      );
      if (ended) return;
      if (frame == null || frame.base64Data.isEmpty) throw '无法读取这张照片';
      Future<String> save() =>
          engine.appendCallLine(card, call, '', user: true, photo: photo);
      if (session != null) {
        if (config.provider == VoiceProvider.ali && muted) throw '请先打开麦克风';
        await session.sharePhoto(frame, () async {
          await save();
        });
        if (!ended && config.provider == VoiceProvider.ali) {
          engine.onToast?.call('照片会随下一句话发送', isError: false);
        }
        return;
      }
      answerTimer?.cancel();
      interrupt();
      final token = revision;
      final saved = recognition.then((_) async {
        if (ended) return;
        final id = await save();
        if (ended) return;
        pendingPhotos[id] = frame;
        if (current(token) && !speaking) schedulePhotoAnswer();
      });
      recognition = saved.catchError((Object _) {
        if (!ended) warn('通话照片未保存');
      });
      await recognition;
    } catch (e) {
      if (!ended) {
        warn(
          e is String
              ? e
              : e is StateError
              ? '通话照片未保存'
              : LunaPhotoPicker.errorMessage(e),
        );
      }
    } finally {
      sharing = false;
    }
  }

  // Leave room for speech; an utterance takes over the pending photo.
  void schedulePhotoAnswer() {
    final token = revision;
    answerTimer?.cancel();
    answerTimer = Timer(const Duration(milliseconds: 500), () {
      if (current(token)) unawaited(answer(token));
    });
  }

  Future<void> answer(int token, {bool greet = false}) async {
    opening = greet;
    final id = LunaRustBridge.beginRequest();
    request = id;
    var receivedReply = false;
    try {
      final history = engine.callHistory(card, call, photos: pendingPhotos);
      if (pendingPhotos.isNotEmpty &&
          !history.turns.any((t) => t.images.isNotEmpty)) {
        pendingPhotos.clear();
        if (history.turns.isEmpty || history.turns.last.role != 'user') return;
      }
      final phrases = voiceCallReply(
        opening: greet,
        cardId: card,
        conversationId: engine.conversationForCard(card)?.id,
        messages: history.turns,
        retainedStart: history.start,
        localTime: LunaRustBridge.formatDeviceLocalTime(DateTime.now()),
        requestId: id,
      );
      if (config.provider == VoiceProvider.deepSeek) {
        final session = speech = DeepSeekSpeech(config, card);
        final heard = await session.play(phrases, (text) {
          receivedReply = true;
          if (current(token)) caption(text);
        });
        if (current(token)) {
          pendingPhotos.clear();
          await engine.appendCallLine(card, call, heard, user: false);
        }
      } else {
        await for (final phrase in phrases) {
          receivedReply = true;
          if (!current(token)) return;
          final bytes = await config.speak(card, phrase);
          if (!current(token)) return;
          caption(phrase);
          final played = await LunaVoice.play(call, bytes);
          if (!played || !current(token)) return;
          pendingPhotos.clear();
          await engine.appendCallLine(card, call, phrase, user: false);
        }
      }
    } catch (e) {
      if (current(token)) {
        await LunaVoice.stop();
        if (current(token)) {
          final withPhoto = pendingPhotos.isNotEmpty && !receivedReply;
          pendingPhotos.clear();
          status = withPhoto
              ? '照片未能处理，请检查连接和模型的图片输入支持'
              : e is StateError
              ? '通话记录未保存'
              : e is String
              ? e
              : e is PlatformException
              ? '通话音频播放失败'
              : '通话服务异常，请重试';
          notifyListeners();
        }
      }
    } finally {
      if (request == id) {
        opening = false;
        request = null;
        speech?.close();
        speech = null;
      }
      LunaRustBridge.cancelRequest(id);
    }
  }

  void shutdown({bool native = false}) {
    if (ended) return;
    ended = true;
    LunaVoice.activeCall = null;
    clock.stop();
    live?.close();
    pendingPhotos.clear();
    interrupt();
    timer?.cancel();
    answerTimer?.cancel();
    subscription.cancel();
    if (!native) unawaited(LunaVoice.command('end'));
    dispose();
  }

  void hangup({bool native = false}) {
    if (ended) return;
    shutdown(native: native);
    if (connected) unawaited(saveRecord());
    onEnd();
  }

  Future<void> saveRecord() async {
    try {
      await engine.finishCall(
        card,
        call,
        clock.elapsed,
        userInitiated: userInitiated,
      );
    } on StateError {
      warn('通话记录未保存');
    }
  }

  Future<void> requestOverlay() async {
    try {
      await LunaVoice.command('requestOverlay');
    } on PlatformException {
      if (!ended) warn('请在手机设置中允许 Luna 显示悬浮窗');
    }
  }

  Future<void> toggle(bool route) async {
    try {
      await LunaVoice.command(
        route ? 'speaker' : 'mute',
        route ? !speaker : !muted,
      );
      if (!ended) {
        if (route) {
          speaker = !speaker;
        } else {
          muted = !muted;
          if (muted && speaking) {
            speaking = false;
            if (pendingPhotos.isNotEmpty && request == null) {
              schedulePhotoAnswer();
            }
          }
          if (muted && status == '正在听') status = '';
        }
        notifyListeners();
      }
    } catch (_) {
      if (!ended) warn('音频设备不可用');
    }
  }

  Widget avatar(double size) => LunaCharacterAvatar(
    cardId: card,
    displayName: LunaRustBridge.displayNameFor(card),
    avatarPath: LunaRustBridge.characterCard(card)?.avatarPath ?? '',
    size: size,
    cornerRadius: size * .38,
  );

  Widget screen(BuildContext context) {
    final name = LunaRustBridge.displayNameFor(card);
    final ink = Theme.of(context).colorScheme.onSurface;
    final duration = callDuration(clock.elapsed);
    Widget button(String label, Glyph icon, bool active, VoidCallback tap) =>
        LunaSurface(
          selected: active,
          semanticsLabel: label,
          borderRadius: 28,
          onTap: connected ? tap : null,
          child: SizedBox.square(
            dimension: 56,
            child: LunaGlyph.fromGlyph(
              icon,
              size: 24,
              color: active ? LunaThemeScope.of(context).accentColor : ink,
            ),
          ),
        );
    return Scaffold(
      backgroundColor: Theme.of(context).colorScheme.surface,
      body: SafeArea(
        child: Center(
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 22),
            child: Column(
              children: [
                Row(
                  children: [
                    IconButton(
                      tooltip: '最小化通话',
                      onPressed: connected
                          ? () => Navigator.of(context).pop()
                          : null,
                      icon: LunaGlyph.expand(size: 23, color: ink),
                    ),
                    const Spacer(),
                    if (connected && !canOverlay)
                      TextButton(
                        onPressed: requestOverlay,
                        child: const Text('开启跨应用小窗'),
                      ),
                  ],
                ),
                const Spacer(),
                avatar(94),
                const SizedBox(height: 24),
                Text(
                  name,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontWeight: FontWeight.w600,
                    fontSize: 24,
                    color: ink,
                  ),
                ),
                const SizedBox(height: 10),
                Text(
                  status.isEmpty ? duration : status,
                  textAlign: TextAlign.center,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: ink.withValues(alpha: .75),
                    fontSize: 16,
                  ),
                ),
                Expanded(
                  flex: 2,
                  child: Center(
                    child: SingleChildScrollView(
                      child: Text(
                        captions ? subtitle : '',
                        textAlign: TextAlign.center,
                        style: TextStyle(fontSize: 19, height: 1.5, color: ink),
                      ),
                    ),
                  ),
                ),
                Row(
                  mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                  children: [
                    button(
                      muted ? '取消静音' : '静音',
                      muted ? LunaGlyphs.muted : LunaGlyphs.microphone,
                      muted,
                      () => toggle(false),
                    ),
                    Builder(
                      builder: (ctx) => button(
                        '分享照片',
                        LunaGlyphs.album,
                        false,
                        () => sharePhoto(ctx),
                      ),
                    ),
                    button('字幕', LunaGlyphs.captions, captions, () {
                      captions = !captions;
                      notifyListeners();
                    }),
                    button(
                      '扬声器',
                      LunaGlyphs.speaker,
                      speaker,
                      () => toggle(true),
                    ),
                  ],
                ),
                const SizedBox(height: 24),
                IconButton.filled(
                  tooltip: '挂断',
                  style: IconButton.styleFrom(
                    backgroundColor: Theme.of(context).colorScheme.error,
                    foregroundColor: Theme.of(context).colorScheme.onError,
                    minimumSize: const Size.square(66),
                  ),
                  onPressed: hangup,
                  icon: LunaGlyph.fromGlyph(
                    LunaGlyphs.hangup,
                    size: 30,
                    filled: true,
                    color: Theme.of(context).colorScheme.onError,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
