import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_sticker_library.dart';
import 'package:luna/src/rust/api/stickers.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';

enum LunaStickerAction { moveToFront, delete }

Future<void> runLunaStickerImport(
  BuildContext context,
  Future<LunaStickerImportResult> Function() operation, {
  bool confirm = false,
}) async {
  try {
    final result = await operation();
    if (!context.mounted) return;
    if (result.limitReached) {
      showLunaToast(context, '最多添加 ${LunaStickerLibrary.limit} 个表情包');
    } else if (result.unreadable) {
      showLunaToast(context, '部分图片无法添加', isError: true);
    } else if (confirm) {
      showLunaToast(
        context,
        result.added == 0 ? '已收藏' : '已存入 ${result.added} 张',
      );
    }
  } catch (error) {
    final denied =
        error is PlatformException && error.code == 'GALLERY_PERMISSION_DENIED';
    if (!denied) LunaDiagnostics.record(LunaEvent.storageFailed);
    if (context.mounted) {
      showLunaToast(context, denied ? '未允许访问相册' : '无法添加表情包', isError: true);
    }
  }
}

Future<void> runLunaStickerAction(
  BuildContext context,
  LunaStickerAction action,
  Iterable<String> ids, {
  LunaStickerLibrary? library,
}) async {
  final target = library ?? LunaStickerLibrary.user;
  try {
    await switch (action) {
      LunaStickerAction.moveToFront => target.moveToFront(ids),
      LunaStickerAction.delete => target.delete(ids),
    };
  } catch (_) {
    LunaDiagnostics.record(LunaEvent.storageFailed);
    if (context.mounted) showLunaToast(context, '无法更新表情包', isError: true);
  }
}

class LunaStickerGrid extends StatelessWidget {
  const LunaStickerGrid({
    super.key,
    required this.items,
    required this.onAdd,
    this.onTap,
    this.selectedIds,
    this.showContextMenu = false,
  });

  static const addKey = Key('luna_sticker_add');
  static Key itemKey(String id) => ValueKey(id);

  final List<StickerDto> items;
  final VoidCallback? onAdd;
  final ValueChanged<StickerDto>? onTap;
  final Set<String>? selectedIds;
  final bool showContextMenu;

  @override
  Widget build(BuildContext context) {
    late final indexById = <String, int>{
      for (final (i, item) in items.indexed) item.stickerId: i + 1,
    };
    return GridView.builder(
      padding: const EdgeInsets.fromLTRB(16, 12, 16, 16),
      keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.manual,
      gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(
        maxCrossAxisExtent: 82,
        crossAxisSpacing: 9,
        mainAxisSpacing: 9,
      ),
      itemCount: items.length + 1,
      findChildIndexCallback: (key) {
        if (key == addKey) return 0;
        if (key is ValueKey<String>) return indexById[key.value];
        return null;
      },
      itemBuilder: (_, index) {
        if (index == 0) return _AddStickerTile(key: addKey, onTap: onAdd);
        final item = items[index - 1];
        return _StickerTile(
          key: itemKey(item.stickerId),
          item: item,
          index: index,
          selected: selectedIds?.contains(item.stickerId),
          onTap: onTap == null ? null : () => onTap!(item),
          showContextMenu: showContextMenu,
        );
      },
    );
  }
}

class _AddStickerTile extends StatelessWidget {
  const _AddStickerTile({super.key, required this.onTap});

  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    if (isStandard) {
      final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
      final bool dark = scheme.brightness == Brightness.dark;
      return Semantics(
        label: '添加表情包',
        button: true,
        enabled: onTap != null,
        child: prism.PressSurface(
          fill: (dark ? scheme.surfaceContainerHighest : scheme.surfaceContainerHigh)
              .withValues(alpha: dark ? 0.65 : 0.45),
          shape: prism.AppShape.all(18),
          inert: onTap == null,
          onPressed: onTap == null
              ? null
              : () {
                  HapticFeedback.selectionClick();
                  onTap!();
                },
          child: CustomPaint(
            painter: _DashedTileBorder(
              scheme.outlineVariant.withValues(alpha: 0.72),
            ),
            child: Center(
              child: LunaGlyph.plus(size: 20, color: scheme.onSurfaceVariant),
            ),
          ),
        ),
      );
    }
    return Semantics(
      label: '添加表情包',
      button: true,
      enabled: onTap != null,
      child: LunaElasticPress(
        pressedScale: .94,
        enabled: onTap != null,
        child: GestureDetector(
          onTap: onTap,
          behavior: HitTestBehavior.opaque,
          child: CustomPaint(
            painter: _DashedTileBorder(ink.withValues(alpha: .48)),
            child: Center(child: LunaGlyph.plus(size: 20, color: ink)),
          ),
        ),
      ),
    );
  }
}

class _DashedTileBorder extends CustomPainter {
  const _DashedTileBorder(this.color);

  final Color color;
  static Size? _cachedSize;
  static Path? _cachedPath;

  static Path _pathFor(Size size) {
    if (_cachedSize == size && _cachedPath != null) return _cachedPath!;
    final outline = Path()
      ..addRRect(
        RRect.fromRectAndRadius(
          (Offset.zero & size).deflate(1),
          const Radius.circular(17),
        ),
      );
    final dashed = Path();
    final metric = outline.computeMetrics().first;
    final count = (metric.length / 11).round().clamp(1, 60);
    final step = metric.length / count;
    for (var index = 0; index < count; index++) {
      final start = step * index;
      dashed.addPath(
        metric.extractPath(start, start + step * .56),
        Offset.zero,
      );
    }
    _cachedSize = size;
    _cachedPath = dashed;
    return dashed;
  }

  @override
  void paint(Canvas canvas, Size size) {
    final pen = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1.5
      ..strokeCap = StrokeCap.round;
    canvas.drawPath(_pathFor(size), pen);
  }

  @override
  bool shouldRepaint(_DashedTileBorder oldDelegate) =>
      color != oldDelegate.color;
}

class _StickerTile extends StatelessWidget {
  const _StickerTile({
    super.key,
    required this.item,
    required this.index,
    required this.selected,
    required this.onTap,
    required this.showContextMenu,
  });

  final StickerDto item;
  final int index;
  final bool? selected;
  final VoidCallback? onTap;
  final bool showContextMenu;

  Future<void> _showMenu(BuildContext context) async {
    final box = context.findRenderObject()! as RenderBox;
    final Rect anchor = box.localToGlobal(Offset.zero) & box.size;
    HapticFeedback.selectionClick();
    if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard) {
      LunaStickerAction? picked;
      await showLunaPrismContextMenu(
        context: context,
        globalPosition: anchor.center,
        avoidGlobalRect: anchor,
        items: <prism.PopupMenuItem>[
          prism.PopupMenuItem(
            label: '移到前面',
            glyph: LunaGlyphs.upArrow,
            onPressed: () {
              HapticFeedback.selectionClick();
              picked = LunaStickerAction.moveToFront;
            },
          ),
          prism.PopupMenuItem(
            label: '删除',
            glyph: LunaGlyphs.trash,
            danger: true,
            section: const prism.PopupMenuSection(),
            onPressed: () {
              HapticFeedback.selectionClick();
              picked = LunaStickerAction.delete;
            },
          ),
        ],
      );
      if (picked != null && context.mounted) {
        await runLunaStickerAction(context, picked!, [item.stickerId]);
      }
      return;
    }
    final action = await showLunaFluidContextMenu<LunaStickerAction>(
      context,
      anchor: anchor,
      dimBackground: false,
      actions: [
        LunaFluidMenuAction(
          value: LunaStickerAction.moveToFront,
          label: '移到前面',
          icon: (ink) => LunaGlyph.upArrow(color: ink),
        ),
        LunaFluidMenuAction(
          value: LunaStickerAction.delete,
          label: '删除',
          icon: (ink) => LunaGlyph.trash(color: ink),
        ),
      ],
    );
    if (action != null && context.mounted) {
      await runLunaStickerAction(context, action, [item.stickerId]);
    }
  }

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final accent = LunaThemeScope.of(context).accentColor;
    final surface =
        LunaBackdropStyle.solidColorOf(context) ??
        Theme.of(context).colorScheme.surface;
    final duration = MediaQuery.disableAnimationsOf(context)
        ? Duration.zero
        : const Duration(milliseconds: 180);
    final Widget tileBody = Stack(
      fit: StackFit.expand,
      children: [
        Padding(
          padding: const EdgeInsets.all(6),
          child: ClipRRect(
            borderRadius: BorderRadius.circular(12),
            child: Image.file(
              File(item.thumbPath),
              fit: BoxFit.contain,
              cacheWidth: 256,
              excludeFromSemantics: true,
              errorBuilder: (_, _, _) =>
                  Center(child: LunaGlyph.sticker(color: ink)),
            ),
          ),
        ),
        Positioned(
          top: 4,
          right: 4,
          child: AnimatedSwitcher(
            duration: duration,
            switchInCurve: Curves.easeOutCubic,
            switchOutCurve: Curves.easeOutCubic,
            transitionBuilder: (child, animation) => FadeTransition(
              opacity: animation.drive(CurveTween(curve: const Interval(0, .8))),
              child: ScaleTransition(
                scale: animation.drive(Tween(begin: .8, end: 1.0)),
                child: child,
              ),
            ),
            child: selected == null
                ? null
                : AnimatedContainer(
                    key: const ValueKey('selection'),
                    duration: duration,
                    width: 22,
                    height: 22,
                    decoration: BoxDecoration(
                      color: selected! ? accent : surface,
                      shape: BoxShape.circle,
                      border: Border.all(color: ink.withValues(alpha: .50)),
                    ),
                    child: AnimatedOpacity(
                      duration: duration,
                      opacity: selected! ? 1 : 0,
                      child: Center(
                        child: LunaGlyph.check(
                          size: 12,
                          color: LunaColors.onFill(accent),
                        ),
                      ),
                    ),
                  ),
          ),
        ),
      ],
    );
    if (isStandard) {
      final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
      final bool dark = scheme.brightness == Brightness.dark;
      final Widget tile = prism.PressSurface(
        fill: selected == true
            ? scheme.primaryContainer.withValues(alpha: 0.55)
            : (dark
                  ? scheme.surfaceContainerHighest
                  : scheme.surfaceContainerHigh),
        shape: prism.AppShape.all(18),
        side: selected == true
            ? BorderSide(color: accent, width: 1.4)
            : BorderSide(
                color: scheme.outlineVariant.withValues(alpha: 0.22),
                width: 0.6,
              ),
        selected: selected == true,
        inert: onTap == null && !showContextMenu,
        clipsChild: true,
        onPressed: onTap,
        child: tileBody,
      );
      return Semantics(
        label: '表情包 $index',
        button: onTap != null || showContextMenu,
        selected: selected,
        child: showContextMenu
            ? GestureDetector(
                behavior: HitTestBehavior.translucent,
                onLongPress: () => _showMenu(context),
                child: tile,
              )
            : tile,
      );
    }
    return Semantics(
      label: '表情包 $index',
      button: onTap != null || showContextMenu,
      selected: selected,
      child: LunaElasticPress(
        pressedScale: .93,
        enabled: onTap != null || showContextMenu,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: onTap,
          onLongPress: showContextMenu ? () => _showMenu(context) : null,
          child: AnimatedContainer(
            duration: duration,
            curve: Curves.easeOutCubic,
            decoration: BoxDecoration(
              color: ink.withValues(alpha: selected == true ? .10 : .045),
              borderRadius: BorderRadius.circular(18),
              border: Border.all(
                color: selected == true ? accent : ink.withValues(alpha: .07),
              ),
            ),
            child: tileBody,
          ),
        ),
      ),
    );
  }
}
