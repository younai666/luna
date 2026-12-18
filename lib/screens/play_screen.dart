import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/play.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_choices.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_floating_navigation_dock.dart';
import 'package:luna/widgets/luna_glass_text_editor.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_surface.dart';

part 'play_room.dart';
part 'play_art.dart';

class PlayScreen extends StatefulWidget {
  const PlayScreen({
    super.key,
    this.active = true,
    this.onAdopt,
    this.onOpen,
    this.onCreate,
  });
  static const screenKey = Key('luna_play_screen');
  final bool active;
  final Future<void> Function(PlayDto)? onAdopt;
  final ValueChanged<String>? onOpen;
  final VoidCallback? onCreate;

  @override
  State<PlayScreen> createState() => _PlayState();
}

class _PlayState extends State<PlayScreen> {
  List<PlayHeadDto> _heads = [];
  final _selected = <String>{};
  String _scene = '';
  bool _reading = false, _failed = false;
  bool? _generating;

  @override
  void initState() {
    super.initState();
    LunaRustBridge.personaLibrary.addListener(_prune);
    if (widget.active) _read();
  }

  @override
  void didUpdateWidget(PlayScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.active && !oldWidget.active) _read();
  }

  @override
  void dispose() {
    LunaRustBridge.personaLibrary.removeListener(_prune);
    super.dispose();
  }

  void _prune() => setState(
    () =>
        _selected.removeWhere((id) => LunaRustBridge.characterCard(id) == null),
  );

  Future<void> _read() async {
    if (_reading ||
        _generating != null ||
        !Platform.isAndroid && !LunaRustBridge.hasMemoryStorage) {
      return;
    }
    _reading = true;
    try {
      await LunaRustBridge.ensureInitialized();
      _heads = await listPlays();
      _failed = false;
    } catch (_) {
      _failed = true;
    } finally {
      if (mounted) setState(() => _reading = false);
    }
  }

  Future<void> _open(bool meet, {PlayHeadDto? saved}) async {
    if (_generating != null || _reading) return;
    if (_failed) {
      await _read();
      return;
    }
    if (!meet && saved == null && _selected.length < 2) {
      showLunaToast(context, '请选择至少两位角色');
      return;
    }
    setState(() => _generating = meet);
    final PlayDto play;
    try {
      play = saved != null
          ? await loadPlay(id: saved.id)
          : await runPlay(
              encounter: meet,
              revision: 0,
              cast: meet ? [] : _selected.toList(),
              text: meet ? '' : _scene,
              direction: !meet,
            );
    } catch (error) {
      if (mounted && widget.active) _error(context, error);
      return;
    } finally {
      if (mounted) setState(() => _generating = null);
    }
    if (!mounted) return;
    setState(() {
      _heads = [play.head, ..._heads.where((h) => h.id != play.head.id)];
      if (!meet && saved == null) _scene = '';
    });
    // Let the first words land on the card before entering the conversation.
    if (meet && saved == null) return;
    if (!widget.active || ModalRoute.of(context)?.isCurrent == false) return;
    await _enter(play, opening: !meet && saved == null);
  }

  Future<void> _enter(PlayDto play, {bool opening = false}) async {
    final route = LunaGlassPageRoute<String>(
      builder: (_) =>
          _PlayRoom(play: play, opening: opening, onAdopt: widget.onAdopt),
    );
    final card = await Navigator.of(context).push(route);
    await route.completed;
    if (!mounted) return;
    unawaited(_read());
    if (card != null) widget.onOpen?.call(card);
  }

  Future<void> _history(List<PlayHeadDto> stages) async {
    final head = await showLunaChoices<PlayHeadDto>(context, [
      for (final h in stages)
        (h, h.title, (ink) => LunaGlyph.scene(color: ink)),
    ], title: '往期剧场');
    if (head != null && mounted) await _open(false, saved: head);
  }

  Future<void> _editScene() async {
    final scene = await _sceneEditor(context, _scene);
    if (scene != null && mounted) setState(() => _scene = scene);
  }

  @override
  Widget build(BuildContext context) {
    final meet = _heads.where((h) => h.encounter).firstOrNull;
    final stages = _heads.where((h) => !h.encounter).toList();
    final busy = _reading || _generating != null;
    final cards = LunaRustBridge.personaLibrary.value.cards;
    return Scaffold(
      key: PlayScreen.screenKey,
      backgroundColor: Colors.transparent,
      body: LunaPageBackdrop(
        isChat: false,
        adaptiveGlass: true,
        child: Builder(
          builder: (context) {
            final ink = LunaBackdropStyle.pageForegroundOf(context);
            final bottom = LunaFloatingNavigationDock.insetOf(context);
            final h = ((MediaQuery.sizeOf(context).height - bottom - 175) / 2)
                .clamp(226.0, 326.0);
            return SafeArea(
              bottom: false,
              child: ListView(
                padding: EdgeInsets.fromLTRB(16, 18, 16, bottom + 20),
                children: [
                  Padding(
                    padding: const EdgeInsets.only(left: 4, bottom: 22),
                    child: Semantics(
                      header: true,
                      child: Text(
                        '不知道做什么，瞎做的',
                        style: TextStyle(
                          color: ink,
                          fontSize: 22,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                    ),
                  ),
                  _Panel(
                    meet: true,
                    height: h,
                    title: '偶遇！认识一下？',
                    active: widget.active,
                    child: Row(
                      children: [
                        Expanded(
                          child: meet == null
                              ? const SizedBox.shrink()
                              : Text(
                                  meet.title,
                                  maxLines: 3,
                                  overflow: TextOverflow.ellipsis,
                                ),
                        ),
                        const SizedBox(width: 12),
                        _ActionButton(
                          label: _failed
                              ? '重试'
                              : meet == null
                              ? '打个招呼'
                              : meet.revision == 1
                              ? '回一句'
                              : '继续聊',
                          busy: _generating == true,
                          onTap: busy ? null : () => _open(true, saved: meet),
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(height: 16),
                  _Panel(
                    meet: false,
                    height: h,
                    title: '小剧场！',
                    active: widget.active,
                    trailing: stages.isEmpty
                        ? null
                        : IconButton(
                            tooltip: '往期剧场',
                            onPressed: busy ? null : () => _history(stages),
                            icon: const LunaGlyph.archive(),
                          ),
                    child: Column(
                      children: [
                        _CastRow(
                          cards: cards,
                          selection: _selected,
                          create: widget.onCreate,
                          enabled: !busy,
                          onChange: (id) => setState(() {
                            if (!_selected.remove(id)) _selected.add(id);
                          }),
                        ),
                        const SizedBox(height: 12),
                        Row(
                          children: [
                            Expanded(
                              child: Tooltip(
                                message: '设定场景',
                                child: TextButton(
                                  style: TextButton.styleFrom(
                                    alignment: Alignment.centerLeft,
                                    foregroundColor:
                                        LunaBackdropStyle.glassForegroundOf(
                                          context,
                                        ),
                                  ),
                                  onPressed: busy ? null : _editScene,
                                  child: Row(
                                    children: [
                                      const LunaGlyph.scene(),
                                      const SizedBox(width: 6),
                                      Flexible(
                                        child: Text(
                                          _scene.isEmpty ? '自由开场' : _scene,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                        ),
                                      ),
                                    ],
                                  ),
                                ),
                              ),
                            ),
                            const SizedBox(width: 8),
                            _ActionButton(
                              label: _failed ? '重试' : '开演',
                              busy: _generating == false,
                              onTap: busy ? null : () => _open(false),
                            ),
                          ],
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            );
          },
        ),
      ),
    );
  }
}

void _error(BuildContext context, Object error) {
  final message =
      error is String &&
          error.length < 38 &&
          !error.contains('http') &&
          !error.contains('sk-')
      ? error
      : '未能完成，请检查文本模型或网络';
  showLunaToast(context, message, isError: true);
}

Future<String?> _sceneEditor(BuildContext context, String value) =>
    showLunaGlassTextEditor(
      context,
      title: '设定场景',
      initialText: value,
      limit: 1200,
      maxLines: 5,
    );

class _ActionButton extends StatelessWidget {
  const _ActionButton({
    required this.label,
    required this.onTap,
    this.busy = false,
  });
  final String label;
  final VoidCallback? onTap;
  final bool busy;
  @override
  Widget build(BuildContext context) {
    final scheme = prism.Theme.of(context).colorScheme;
    return Semantics(
      button: true,
      label: label,
      enabled: onTap != null,
      excludeSemantics: true,
      onTap: onTap,
      child: prism.PressSurface(
        fill: scheme.primary,
        inkColor: scheme.onPrimary,
        shape: const StadiumBorder(),
        onPressed: onTap,
        inert: onTap == null,
        padding: const EdgeInsets.symmetric(horizontal: 21, vertical: 12),
        child: Stack(
          alignment: Alignment.center,
          children: [
            Visibility(
              visible: !busy,
              maintainSize: true,
              maintainAnimation: true,
              maintainState: true,
              child: Text(
                label,
                style: TextStyle(
                  color: scheme.onPrimary,
                  fontSize: 15,
                  height: 1.35,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
            if (busy)
              SizedBox.square(
                dimension: 18,
                child: CircularProgressIndicator(
                  strokeWidth: 2,
                  color: scheme.onPrimary,
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _CastRow extends StatelessWidget {
  const _CastRow({
    required this.cards,
    required this.selection,
    required this.onChange,
    this.enabled = true,
    this.create,
  });
  final List<CharacterCardDto> cards;
  final Set<String> selection;
  final ValueChanged<String> onChange;
  final VoidCallback? create;
  final bool enabled;
  @override
  Widget build(BuildContext context) {
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final scheme = prism.Theme.of(context).colorScheme;
    return SizedBox(
      height: 58 + MediaQuery.textScalerOf(context).scale(18),
      child: ListView.builder(
        scrollDirection: Axis.horizontal,
        itemCount: cards.length + (create == null ? 0 : 1),
        itemBuilder: (context, index) {
          final card = cards.elementAtOrNull(index);
          final chosen = card != null && selection.contains(card.id);
          final label = card?.displayName ?? '添加角色';
          void tap() {
            if (card == null) {
              create?.call();
              return;
            }
            if (!chosen && selection.length >= 8) {
              showLunaToast(context, '最多选择八位角色');
              return;
            }
            onChange(card.id);
          }

          return Semantics(
            label: label,
            button: true,
            selected: chosen,
            enabled: enabled,
            excludeSemantics: true,
            onTap: enabled ? tap : null,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: enabled ? tap : null,
              child: SizedBox(
                width: 70,
                child: Column(
                  children: [
                    Stack(
                      children: [
                        AnimatedContainer(
                          duration: context.motionDuration(
                            const Duration(milliseconds: 180),
                          ),
                          padding: const EdgeInsets.all(3),
                          decoration: BoxDecoration(
                            shape: BoxShape.circle,
                            border: Border.all(
                              color: chosen
                                  ? scheme.primary
                                  : Colors.transparent,
                              width: 2,
                            ),
                          ),
                          child: card == null
                              ? SizedBox.square(
                                  dimension: 40,
                                  child: Center(
                                    child: LunaGlyph.plus(color: ink),
                                  ),
                                )
                              : LunaCharacterAvatar(
                                  cardId: card.id,
                                  displayName: label,
                                  avatarPath: card.avatarPath,
                                  size: 40,
                                ),
                        ),
                        if (chosen)
                          Positioned(
                            right: 0,
                            bottom: 0,
                            child: CircleAvatar(
                              radius: 9,
                              backgroundColor: scheme.primary,
                              child: LunaGlyph.check(
                                size: 12,
                                color: scheme.onPrimary,
                              ),
                            ),
                          ),
                      ],
                    ),
                    const SizedBox(height: 3),
                    Text(
                      label,
                      style: TextStyle(color: ink, fontSize: 13, height: 1.25),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ],
                ),
              ),
            ),
          );
        },
      ),
    );
  }
}
