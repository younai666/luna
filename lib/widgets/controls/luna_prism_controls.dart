part of '../luna_surface.dart';

class LunaPrismSegmentedControl<T> extends StatelessWidget {
  const LunaPrismSegmentedControl({
    super.key,
    required this.segments,
    required this.value,
    required this.onChanged,
    this.allowDeselect = false,
    this.height = 44.0,
    this.inset = 4.0,
  });

  final List<(T, String)> segments;
  final T value;
  final ValueChanged<T> onChanged;
  final bool allowDeselect;
  final double height;
  final double inset;

  @override
  Widget build(BuildContext context) {
    if (!allowDeselect && height == 44.0 && inset == 4.0) {
      return prism.SegmentedControl<T>(
        segments: segments,
        value: value,
        onChanged: (T next) {
          HapticFeedback.selectionClick();
          onChanged(next);
        },
      );
    }

    final prism.ColorScheme colorScheme = prism.Theme.of(context).colorScheme;
    final bool isLiquid =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.liquidGlass;
    final Color glassInk = LunaBackdropStyle.glassForegroundOf(context);
    final int count = segments.length;
    final int index = segments.indexWhere((segment) => segment.$1 == value);
    final Duration alignDuration = context.motionDuration(
      const Duration(milliseconds: 250),
    );
    final Duration textDuration = context.motionDuration(
      const Duration(milliseconds: 200),
    );
    final Color trackColor = isLiquid
        ? glassInk.withValues(alpha: 0.10)
        : context.raisedSurfaceLevel.colorOf(colorScheme);
    final Color thumbColor = isLiquid
        ? LunaColors.accentOnGlass(context, colorScheme.primary)
        : colorScheme.primary;
    final Color activeText = isLiquid
        ? LunaColors.onFill(thumbColor)
        : colorScheme.onPrimary;
    final Color idleText = isLiquid
        ? glassInk.withValues(alpha: 0.72)
        : colorScheme.onSurfaceVariant;

    return Container(
      height: height,
      padding: EdgeInsets.all(inset),
      decoration: ShapeDecoration(color: trackColor, shape: prism.AppShape.full),
      child: Stack(
        children: <Widget>[
          if (count > 0)
            Positioned.fill(
              child: AnimatedOpacity(
                opacity: index >= 0 ? 1.0 : 0.0,
                duration: textDuration,
                curve: Curves.easeOutCubic,
                child: AnimatedAlign(
                  duration: alignDuration,
                  curve: Curves.easeOutCubic,
                  alignment: AlignmentDirectional(
                    count <= 1
                        ? 0.0
                        : (index.clamp(0, count - 1) * 2 / (count - 1)) - 1.0,
                    0.0,
                  ),
                  child: FractionallySizedBox(
                    widthFactor: 1 / count,
                    heightFactor: 1.0,
                    child: DecoratedBox(
                      decoration: ShapeDecoration(
                        color: thumbColor,
                        shape: prism.AppShape.full,
                      ),
                    ),
                  ),
                ),
              ),
            ),
          Row(
            children: <Widget>[
              for (final (option, label) in segments)
                Expanded(
                  child: prism.PressSurface(
                    fill: const Color(0x00000000),
                    shape: prism.AppShape.full,
                    look: option == value
                        ? prism.PressLook.none
                        : prism.PressLook.ink,
                    ringStandsOff: option == value,
                    selected: option == value,
                    childFills: true,
                    onPressed: () {
                      HapticFeedback.selectionClick();
                      onChanged(option);
                    },
                    child: Center(
                      child: AnimatedDefaultTextStyle(
                        duration: textDuration,
                        style: prism.AppTextStyle.subheadline
                            .of(context, emphasized: option == value)
                            .copyWith(
                              color: option == value ? activeText : idleText,
                            ),
                        child: Text(
                          label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    ),
                  ),
                ),
            ],
          ),
        ],
      ),
    );
  }
}

@immutable
class LunaOptionChoice<T> {
  const LunaOptionChoice({
    required this.value,
    required this.label,
    this.subtitle,
    this.glyph,
  });

  final T value;
  final String label;
  final String? subtitle;
  final prism.Glyph? glyph;
}

class LunaPrismOptionButton<T> extends StatelessWidget {
  const LunaPrismOptionButton({
    super.key,
    required this.value,
    required this.choices,
    required this.onSelected,
    this.buttonKey,
    this.semanticsLabel,
  });

  final T value;
  final List<LunaOptionChoice<T>> choices;
  final ValueChanged<T> onSelected;
  final Key? buttonKey;
  final String? semanticsLabel;

  @override
  Widget build(BuildContext context) {
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final LunaOptionChoice<T> active = choices.firstWhere(
      (choice) => choice.value == value,
      orElse: () => choices.first,
    );
    return prism.PopupAnchor(
      placement: prism.PopupPlacement.overAnchorEnd,
      targetBuilder: (open) => Semantics(
        button: true,
        label: semanticsLabel ?? active.label,
        child: prism.PressSurface(
          key: buttonKey,
          fill: context.raisedSurfaceLevel.colorOf(scheme),
          shape: prism.AppShape.full,
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
          onPressed: () {
            HapticFeedback.selectionClick();
            open();
          },
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              DefaultTextStyle(
                style: prism.AppTextStyle.subheadline
                    .of(context, emphasized: true)
                    .copyWith(color: scheme.onSurface),
                child: prism.PopupValueText(active.label),
              ),
              const SizedBox(width: 6),
              LunaSmoothGlyphIcon(
                prism.Glyphs.picker,
                size: 16,
                color: scheme.onSurfaceVariant,
              ),
            ],
          ),
        ),
      ),
      popupBuilder: (_) => prism.PopupMenu(
        items: <prism.PopupMenuItem>[
          for (final choice in choices)
            prism.PopupMenuItem(
              label: choice.label,
              subtitle: choice.subtitle,
              glyph: choice.glyph,
              checked: choice.value == value,
              onPressed: () {
                HapticFeedback.selectionClick();
                onSelected(choice.value);
              },
            ),
        ],
      ),
    );
  }
}

Future<T?> showLunaPrismSnapSheet<T>({
  required BuildContext context,
  required prism.SnapSheetBuilder builder,
  List<double> detents = prism.snapSheetDetents,
  double? minContentHeight,
  bool fitsContent = true,
}) {
  final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
  final LunaResolvedTheme resolved = LunaThemeScope.of(context);
  final Color? backdrop = LunaBackdropStyle.solidColorOf(context);
  final bool adaptive =
      LunaBackdropStyle.glassToneOf(context) != LunaGlassTone.darkOverLight;
  final List<double> effectiveDetents;
  if (minContentHeight != null) {
    final double viewportH = math.max(1.0, MediaQuery.sizeOf(context).height);
    final double first = (minContentHeight / viewportH).clamp(0.22, 0.76);
    final double second = math.max(first, detents.last.clamp(first, 0.90));
    effectiveDetents = (second - first) < 0.04
        ? <double>[first]
        : <double>[first, second];
  } else {
    effectiveDetents = detents;
  }
  return Navigator.of(context).push<T>(
    prism.SnapSheetRoute<T>(
      builder: (BuildContext sheetContext, ScrollController? controller) {
        return LunaThemeScope(
          resolved: resolved,
          child: LunaBackdropStyle(
            solidColor: backdrop,
            adaptiveGlass: adaptive,
            child: Builder(
              builder: (BuildContext innerContext) =>
                  builder(innerContext, controller),
            ),
          ),
        );
      },
      detents: effectiveDetents,
      fitsContent: fitsContent,
      sheetBarrierColor: scheme.modalScrim,
      barrierLabel: lunaCloseLabelOf(context),
    ),
  );
}

class LunaSheetDragHandle extends StatelessWidget {
  const LunaSheetDragHandle({super.key});

  static const double width = 32.0;
  static const double height = 4.0;

  @override
  Widget build(BuildContext context) {
    final bool isLiquid =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.liquidGlass;
    final Color color = isLiquid
        ? LunaBackdropStyle.glassForegroundOf(context).withValues(alpha: 0.34)
        : prism.Theme.of(context).colorScheme.onSurfaceVariant.withValues(
            alpha: 0.40,
          );
    return Padding(
      padding: const EdgeInsets.only(top: 16.0, bottom: 10.0),
      child: Container(
        alignment: Alignment.center,
        width: width,
        height: height,
        decoration: ShapeDecoration(color: color, shape: prism.AppShape.full),
      ),
    );
  }
}

class LunaPrismSheetContent extends StatelessWidget {
  const LunaPrismSheetContent({
    super.key,
    required this.child,
    this.padding = const EdgeInsets.fromLTRB(22.0, 4.0, 22.0, 20.0),
  });

  final Widget child;
  final EdgeInsets padding;

  @override
  Widget build(BuildContext context) {
    final double safeBottom = MediaQuery.paddingOf(context).bottom;
    final Widget body = SingleChildScrollView(
      primary: true,
      physics: const ClampingScrollPhysics(),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          const Center(child: LunaSheetDragHandle()),
          Padding(
            padding: EdgeInsets.fromLTRB(
              padding.left,
              padding.top,
              padding.right,
              padding.bottom + safeBottom,
            ),
            child: child,
          ),
        ],
      ),
    );
    if (LunaThemeScope.surfaceStyleOf(context) ==
        LunaSurfaceStyle.liquidGlass) {
      return Material(
        type: MaterialType.transparency,
        child: LiquidGlassCard(
          borderRadius: prism.AppCorner.xxl,
          frostStrength: 0.56,
          rimIntensity: 0.72,
          overlayStyle: LiquidGlassOverlayStyle.frosted,
          child: body,
        ),
      );
    }
    return Material(
      type: MaterialType.transparency,
      child: prism.SurfaceScope(
        level: prism.SurfaceLevel.page,
        child: body,
      ),
    );
  }
}

class LunaDialogPillButton extends StatelessWidget {
  const LunaDialogPillButton({
    super.key,
    required this.label,
    required this.fill,
    required this.foreground,
    required this.onPressed,
    this.minWidth = 68,
    this.minHeight = 42,
    this.fontWeight = FontWeight.w600,
    this.padding = const EdgeInsets.symmetric(horizontal: 18, vertical: 10),
  });

  final String label;
  final Color fill;
  final Color foreground;
  final VoidCallback? onPressed;
  final double minWidth;
  final double minHeight;
  final FontWeight fontWeight;
  final EdgeInsetsGeometry padding;

  @override
  Widget build(BuildContext context) {
    final bool enabled = onPressed != null;
    return Semantics(
      button: true,
      enabled: enabled,
      child: prism.PressSurface(
        fill: fill,
        shape: prism.AppShape.full,
        inert: !enabled,
        showsHover: enabled,
        onPressed: enabled
            ? () {
                HapticFeedback.selectionClick();
                onPressed!();
              }
            : null,
        child: ConstrainedBox(
          constraints: BoxConstraints(minWidth: minWidth, minHeight: minHeight),
          child: Padding(
            padding: padding,
            child: Center(
              widthFactor: 1,
              child: Text(
                label,
                style: TextStyle(
                  color: foreground,
                  fontSize: 14,
                  fontWeight: fontWeight,
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

Future<void> showLunaPrismContextMenu({
  required BuildContext context,
  required List<prism.PopupMenuItem> items,
  required Offset globalPosition,
  Rect? avoidGlobalRect,
  Key? menuKey,
}) {
  if (items.isEmpty) return Future<void>.value();
  final NavigatorState? navigator = Navigator.maybeOf(context);
  final RenderObject? navBox = navigator?.context.findRenderObject();
  if (navigator == null || navBox is! RenderBox || !navBox.hasSize) {
    return Future<void>.value();
  }
  final Offset point = navBox.globalToLocal(globalPosition);
  final Rect? avoid = avoidGlobalRect == null
      ? null
      : Rect.fromPoints(
          navBox.globalToLocal(avoidGlobalRect.topLeft),
          navBox.globalToLocal(avoidGlobalRect.bottomRight),
        );
  final LunaResolvedTheme resolved = LunaThemeScope.of(context);
  return navigator.push<void>(
    prism.AnchoredPopupRoute<void>(
      barrierLabel: lunaCloseLabelOf(context),
      placement: prism.PopupPlacement.belowPoint,
      elevated: prism.ElevatedSurfaceTheme.isIn(context),
      anchorOf: () => point & Size.zero,
      avoid: avoid,
      builder: (_) => LunaSurface.wrapTheme(
        resolved,
        prism.PopupMenu(key: menuKey, items: items),
      ),
    ),
  );
}
