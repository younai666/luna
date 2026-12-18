part of 'play_screen.dart';

enum _Option { keep, cast, scene, end }

class _PlayRoom extends StatefulWidget {
  const _PlayRoom({required this.play, required this.opening, this.onAdopt});
  final PlayDto play;
  final bool opening;
  final Future<void> Function(PlayDto)? onAdopt;
  @override
  State<_PlayRoom> createState() => _RoomState();
}

class _RoomState extends State<_PlayRoom> {
  late PlayDto _play = widget.play;
  late final _cast = _play.cast.toSet();
  final _input = TextEditingController();
  final _scroll = ScrollController();
  late int _shown = widget.opening ? 1 : _play.lines.length;
  Timer? _timer;
  bool _paused = false, _busy = false;
  PlayLineDto? _pending;
  bool get _meet => _play.head.encounter;
  bool get _running => _shown < _play.lines.length;

  @override
  void initState() {
    super.initState();
    _advance();
  }

  @override
  void dispose() {
    _timer?.cancel();
    _input.dispose();
    _scroll.dispose();
    super.dispose();
  }

  // One model response per act. Playback never schedules another paid call.
  void _advance() {
    _timer?.cancel();
    if (_paused || !_running) return;
    final length = _play.lines[_shown - 1].text.characters.length;
    _timer = Timer(
      Duration(milliseconds: (650 + length * 55).clamp(1050, 4400)),
      () {
        if (!mounted) return;
        final follow = _scroll.hasClients && _scroll.offset < 60;
        setState(() => _shown++);
        if (follow) _bottom();
        _advance();
      },
    );
  }

  void _bottom() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_scroll.hasClients) return;
      if (MediaQuery.disableAnimationsOf(context)) {
        _scroll.jumpTo(0);
      } else {
        _scroll.animateTo(
          0,
          duration: const Duration(milliseconds: 230),
          curve: Curves.easeOutCubic,
        );
      }
    });
  }

  Future<void> _run({String? scene}) async {
    if (_busy || _running) return;
    final text = scene ?? _input.text.trim();
    if (_meet && text.isEmpty) return;
    if (scene == null) _input.clear();
    setState(() {
      _busy = true;
      if (text.isNotEmpty) {
        _pending = PlayLineDto(
          speaker: scene == null ? 'me' : '',
          name: '',
          text: text,
          at: 0,
        );
      }
    });
    _bottom();
    try {
      final next = await runPlay(
        id: _play.head.id,
        revision: _play.head.revision,
        encounter: _meet,
        cast: _cast.toList(),
        text: text,
        direction: scene != null,
      );
      if (!mounted) return;
      setState(() {
        final first = _play.lines.length + (text.isEmpty ? 0 : 1);
        _play = next;
        _shown = _meet ? next.lines.length : first + 1;
        _paused = false;
      });
      _bottom();
      _advance();
    } catch (e) {
      if (mounted) {
        if (scene == null) _input.text = text;
        _error(context, e);
      }
    } finally {
      if (mounted) {
        setState(() {
          _pending = null;
          _busy = false;
        });
      }
    }
  }

  Future<void> _options() async {
    final wasPlaying = _running && !_paused;
    _timer?.cancel();
    try {
      final option = await showLunaChoices<_Option>(context, [
        if (_meet &&
            widget.onAdopt != null &&
            _play.lines.any((l) => l.speaker == 'me'))
          (_Option.keep, '加为联系人', (c) => LunaGlyph.addPerson(color: c)),
        if (!_meet) ...[
          (_Option.cast, '调整角色', (c) => LunaGlyph.groupChat(color: c)),
          (_Option.scene, '改变场景', (c) => LunaGlyph.scene(color: c)),
        ],
        (
          _Option.end,
          _meet ? '结束偶遇' : '删除剧场',
          (c) => LunaGlyph.trash(color: c),
        ),
      ]);
      if (!mounted || option == null) return;
      switch (option) {
        case _Option.cast:
          await _editCast();
        case _Option.scene:
          final scene = await _sceneEditor(context, '');
          if (!mounted || scene == null || scene.trim().isEmpty) return;
          setState(() => _shown = _play.lines.length);
          await _run(scene: scene);
        case _Option.keep:
          setState(() => _busy = true);
          await widget.onAdopt!(_play);
          if (mounted) {
            Navigator.pop(
              context,
              _play.lines.firstWhere((l) => l.speaker.isNotEmpty).speaker,
            );
          }
        case _Option.end:
          final yes = await showLunaDestructiveConfirmation(
            context,
            title: _meet ? '结束偶遇并删除这段对话？' : '删除这场小剧场？',
            confirmLabel: _meet ? '结束' : '删除',
          );
          if (!mounted || !yes) return;
          setState(() => _busy = true);
          await deletePlay(id: _play.head.id, revision: _play.head.revision);
          if (mounted) Navigator.pop(context);
      }
    } catch (e) {
      if (mounted) _error(context, e);
    } finally {
      if (mounted) {
        if (_busy) setState(() => _busy = false);
        if (wasPlaying) _advance();
      }
    }
  }

  Future<void> _editCast() async {
    final cards = LunaRustBridge.personaLibrary.value.cards;
    final ids = _cast.where((id) => cards.any((c) => c.id == id)).toSet();
    await showLunaPrismSnapSheet<void>(
      context: context,
      minContentHeight: 210,
      builder: (sheet, _) => StatefulBuilder(
        builder: (context, change) => LunaPrismSheetContent(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              _CastRow(
                cards: cards,
                selection: ids,
                onChange: (id) => change(() {
                  if (!ids.remove(id)) ids.add(id);
                }),
              ),
              const SizedBox(height: 18),
              _ActionButton(
                label: '确定',
                onTap: () {
                  if (ids.length < 2) {
                    showLunaToast(context, '请选择至少两位角色');
                    return;
                  }
                  _cast
                    ..clear()
                    ..addAll(ids);
                  Navigator.pop(sheet);
                },
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _line(PlayLineDto line, Color ink) {
    if (line.speaker.isEmpty) {
      return Padding(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
        child: Text(
          line.text,
          textAlign: TextAlign.center,
          style: TextStyle(
            color: ink.withValues(alpha: .8),
            fontSize: 15,
            height: 1.65,
          ),
        ),
      );
    }
    final me = line.speaker == 'me';
    final card = LunaRustBridge.characterCard(line.speaker);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 7),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisAlignment: me ? MainAxisAlignment.end : MainAxisAlignment.start,
        children: [
          if (!me) ...[
            LunaCharacterAvatar(
              cardId: line.speaker,
              displayName: line.name,
              avatarPath: card?.avatarPath ?? '',
              size: 36,
            ),
            const SizedBox(width: 10),
          ] else
            const SizedBox(width: 46),
          Flexible(
            child: LunaSurface(
              borderRadius: prism.AppCorner.lg,
              selected: me,
              fillsSelection: me,
              borderSide: me ? BorderSide.none : null,
              padding: const EdgeInsets.symmetric(horizontal: 15, vertical: 11),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  if (!me && !_meet)
                    Padding(
                      padding: const EdgeInsets.only(bottom: 4),
                      child: Text(
                        line.name,
                        style: TextStyle(
                          color: ink,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                    ),
                  Text(
                    line.text,
                    style: TextStyle(
                      color:
                          me &&
                              LunaThemeScope.surfaceStyleOf(context) ==
                                  LunaSurfaceStyle.standard
                          ? prism.Theme.of(context).colorScheme.onPrimary
                          : ink,
                      height: 1.5,
                      fontSize: 16,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _composer(Color ink) {
    if (_running) {
      return Row(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          _ActionButton(
            label: _paused ? '继续' : '暂停',
            onTap: () {
              setState(() => _paused = !_paused);
              _advance();
            },
          ),
          const SizedBox(width: 10),
          TextButton(
            onPressed: () {
              _timer?.cancel();
              setState(() => _shown = _play.lines.length);
              _bottom();
            },
            child: Text('看完本幕', style: TextStyle(color: ink)),
          ),
        ],
      );
    }
    return LunaSurface(
      borderRadius: prism.AppCorner.xl,
      padding: const EdgeInsets.fromLTRB(16, 6, 6, 6),
      child: Row(
        children: [
          Expanded(
            child: TextField(
              controller: _input,
              minLines: 1,
              maxLines: 4,
              maxLength: 1200,
              readOnly: _busy,
              style: TextStyle(fontSize: 16, color: ink),
              decoration: InputDecoration(
                border: InputBorder.none,
                counterText: '',
                hintText: _meet ? '说点什么' : '加入对话',
                hintStyle: TextStyle(color: ink.withValues(alpha: .58)),
              ),
            ),
          ),
          ValueListenableBuilder(
            valueListenable: _input,
            builder: (context, value, _) {
              final empty = value.text.trim().isEmpty;
              return _ActionButton(
                label: empty && !_meet ? '下一幕' : '发送',
                busy: _busy,
                onTap: _busy || _meet && empty ? null : () => _run(),
              );
            },
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) => PopScope<String>(
    canPop: !_busy,
    child: Scaffold(
      backgroundColor: Colors.transparent,
      body: LunaPageBackdrop(
        isChat: false,
        adaptiveGlass: true,
        child: Builder(
          builder: (context) {
            final ink = LunaBackdropStyle.glassForegroundOf(context);
            return SafeArea(
              child: Column(
                children: [
                  LunaGlassPageHeader(
                    title: _meet ? _play.lines[1].name : _play.head.title,
                    onBack: () => Navigator.maybePop(context),
                    trailing: IconButton(
                      tooltip: '更多操作',
                      onPressed: _busy ? null : _options,
                      icon: LunaGlyph.more(color: ink),
                    ),
                  ),
                  Expanded(
                    child: Align(
                      alignment: Alignment.topCenter,
                      child: ListView.builder(
                        shrinkWrap: true,
                        controller: _scroll,
                        reverse: true,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 16,
                          vertical: 12,
                        ),
                        keyboardDismissBehavior:
                            ScrollViewKeyboardDismissBehavior.onDrag,
                        itemCount: _shown + (_pending != null ? 1 : 0),
                        itemBuilder: (context, i) {
                          final index =
                              _shown - 1 - i + (_pending != null ? 1 : 0);
                          if (index == _shown) return _line(_pending!, ink);
                          return KeyedSubtree(
                            key: ValueKey(index),
                            child: _line(_play.lines[index], ink),
                          );
                        },
                      ),
                    ),
                  ),
                  Padding(
                    padding: const EdgeInsets.fromLTRB(14, 6, 14, 12),
                    child: _composer(ink),
                  ),
                ],
              ),
            );
          },
        ),
      ),
    ),
  );
}
