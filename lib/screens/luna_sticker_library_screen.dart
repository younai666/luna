import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_sticker_library.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_sticker_grid.dart';

class LunaStickerLibraryScreen extends StatefulWidget {
  const LunaStickerLibraryScreen({super.key, this.ai = false});

  static const manageKey = Key('luna_sticker_manage');
  final bool ai;

  @override
  State<LunaStickerLibraryScreen> createState() =>
      _LunaStickerLibraryScreenState();
}

class _LunaStickerLibraryScreenState extends State<LunaStickerLibraryScreen> {
  final _selection = <String>{};
  bool _managing = false;
  bool _busy = false;

  LunaStickerLibrary get _library =>
      widget.ai ? LunaStickerLibrary.ai : LunaStickerLibrary.user;
  String get _title => widget.ai ? '表情集' : '表情包';

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      await _library.load();
    } catch (_) {
      if (mounted) showLunaToast(context, '无法读取表情包', isError: true);
    }
  }

  void _toggleManaging() {
    HapticFeedback.selectionClick();
    setState(() {
      _managing = !_managing;
      _selection.clear();
    });
  }

  Future<void> _add() async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      await runLunaStickerImport(context, _library.importFromGallery);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _apply(LunaStickerAction action) async {
    if (_busy || _selection.isEmpty) return;
    final ids = _selection.toList();
    setState(() {
      _busy = true;
      _selection.clear();
    });
    try {
      await runLunaStickerAction(context, action, ids, library: _library);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) => PopScope<void>(
    canPop: !_managing,
    onPopInvokedWithResult: (didPop, _) {
      if (!didPop && _managing) _toggleManaging();
    },
    child: Scaffold(
      body: LunaPageBackdrop(
        isChat: false,
        adaptiveGlass: true,
        child: SafeArea(
          child: ListenableBuilder(
            listenable: _library.changes,
            builder: (context, _) {
              final items = _library.items;
              final bool isStandard =
                  LunaThemeScope.surfaceStyleOf(context) ==
                  LunaSurfaceStyle.standard;
              final prism.ColorScheme scheme = prism.Theme.of(
                context,
              ).colorScheme;
              final Color accent = isStandard
                  ? scheme.primary
                  : Theme.of(context).colorScheme.primary;
              final Color onAccent = isStandard
                  ? scheme.onPrimary
                  : LunaColors.onFill(accent);
              final ink = LunaBackdropStyle.glassForegroundOf(context);
              final Color deleteFill = isStandard
                  ? scheme.errorContainer
                  : (widget.ai ? accent : ink.withValues(alpha: .10));
              final Color deleteInk = isStandard
                  ? scheme.onErrorContainer
                  : (widget.ai ? onAccent : ink);
              return Column(
                children: [
                  Padding(
                    padding: const EdgeInsets.fromLTRB(16, 10, 16, 4),
                    child: LunaGlassPageHeader(
                      title:
                          '$_title (${items.length}/${LunaStickerLibrary.limit})',
                      onBack: () => Navigator.of(context).maybePop(),
                      trailing: LiquidGlassCircleButton(
                        key: LunaStickerLibraryScreen.manageKey,
                        semanticsLabel: _managing ? '完成管理' : '管理$_title',
                        onTap: _toggleManaging,
                        child: AnimatedSwitcher(
                          duration: MediaQuery.disableAnimationsOf(context)
                              ? Duration.zero
                              : const Duration(milliseconds: 185),
                          child: _managing
                              ? DecoratedBox(
                                  key: const ValueKey('active'),
                                  decoration: BoxDecoration(
                                    color: accent,
                                    shape: BoxShape.circle,
                                  ),
                                  child: SizedBox.square(
                                    dimension: 32,
                                    child: Center(
                                      child: LunaGlyph.check(color: onAccent),
                                    ),
                                  ),
                                )
                              : LunaGlyph.selectTiles(
                                  key: const ValueKey('manage'),
                                  color: ink,
                                ),
                        ),
                      ),
                    ),
                  ),
                  Expanded(
                    child: LunaStickerGrid(
                      items: items,
                      onAdd: _busy ? null : _add,
                      selectedIds: _managing ? _selection : null,
                      onTap: !_managing || _busy
                          ? null
                          : (item) {
                              HapticFeedback.selectionClick();
                              setState(() {
                                if (!_selection.add(item.stickerId)) {
                                  _selection.remove(item.stickerId);
                                }
                              });
                            },
                    ),
                  ),
                  LunaGlassReveal(
                    child: !_managing
                        ? null
                        : Padding(
                            padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
                            child: Row(
                              spacing: 10,
                              children: [
                                if (!widget.ai)
                                  Expanded(
                                    child: _BatchButton(
                                      label: '移到前面',
                                      icon: LunaGlyph.upArrow(color: onAccent),
                                      fill: accent,
                                      ink: onAccent,
                                      onTap: _selection.isEmpty || _busy
                                          ? null
                                          : () => _apply(
                                              LunaStickerAction.moveToFront,
                                            ),
                                    ),
                                  ),
                                Expanded(
                                  child: _BatchButton(
                                    label: '删除',
                                    icon: LunaGlyph.trash(color: deleteInk),
                                    fill: deleteFill,
                                    ink: deleteInk,
                                    onTap: _selection.isEmpty || _busy
                                        ? null
                                        : () =>
                                              _apply(LunaStickerAction.delete),
                                  ),
                                ),
                              ],
                            ),
                          ),
                  ),
                ],
              );
            },
          ),
        ),
      ),
    ),
  );
}

class _BatchButton extends StatelessWidget {
  const _BatchButton({
    required this.label,
    required this.icon,
    required this.fill,
    required this.ink,
    this.onTap,
  });

  final String label;
  final Widget icon;
  final Color fill;
  final Color ink;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) => AnimatedOpacity(
    opacity: onTap == null ? .48 : 1,
    duration: MediaQuery.disableAnimationsOf(context)
        ? Duration.zero
        : const Duration(milliseconds: 170),
    child: Semantics(
      button: true,
      enabled: onTap != null,
      child: prism.PressSurface(
        fill: fill,
        shape: prism.AppShape.full,
        inert: onTap == null,
        showsHover: onTap != null,
        onPressed: onTap == null
            ? null
            : () {
                HapticFeedback.selectionClick();
                onTap!();
              },
        child: SizedBox(
          height: 46,
          child: Row(
            mainAxisAlignment: MainAxisAlignment.center,
            spacing: 8,
            children: [
              icon,
              Text(
                label,
                style: TextStyle(color: ink, fontWeight: FontWeight.w600),
              ),
            ],
          ),
        ),
      ),
    ),
  );
}
