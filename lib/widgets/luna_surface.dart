import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:prism_ui/icons/icons.dart' as prism_icons;
import 'package:luna/theme/luna_prism.dart' as prism;

/// Unified dual-material surface for Luna (U1–U4 foundation).
///
/// - In `standard` mode (default): renders a zero-shader Material You tonal
///   surface with `prism_ui`'s continuous superellipse corners and nested
///   [prism.SurfaceScope] elevation hierarchy. Over custom wallpapers, applies
///   a crisp, high-legibility translucent tonal fill.
/// - In `liquid_glass` mode: delegates to Luna's refractive [LiquidGlassCard].
class LunaSurface extends StatelessWidget {
  const LunaSurface({
    super.key,
    required this.child,
    this.level,
    this.borderRadius = prism.AppCorner.xl,
    this.padding = EdgeInsets.zero,
    this.onTap,
    this.selected = false,
    this.fillsSelection = false,
    this.borderSide,
    this.clipsChild = true,
    this.rimAngleRad = 0.0,
    this.rimIntensity = 0.64,
    this.frostStrength = 0.40,
    this.semanticsLabel,
  });

  final Widget child;
  final prism.SurfaceLevel? level;
  final double borderRadius;
  final EdgeInsetsGeometry padding;
  final VoidCallback? onTap;
  final bool selected;
  final bool fillsSelection;
  final BorderSide? borderSide;
  final bool clipsChild;
  final double rimAngleRad;
  final double rimIntensity;
  final double frostStrength;
  final String? semanticsLabel;

  static Color tonalFillOf(
    BuildContext context, {
    prism.SurfaceLevel? level,
    bool? overWallpaper,
  }) {
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final prism.SurfaceLevel target = level ?? context.raisedSurfaceLevel;
    final Color base = target.colorOf(scheme);
    final bool wallpaper =
        overWallpaper ?? LunaBackdropStyle.hasWallpaperOf(context);
    if (!wallpaper) return base;
    return base.withValues(
      alpha: scheme.brightness == Brightness.dark ? 0.84 : 0.88,
    );
  }

  @override
  Widget build(BuildContext context) {
    final LunaSurfaceStyle style = LunaThemeScope.surfaceStyleOf(context);
    if (style == LunaSurfaceStyle.liquidGlass) {
      return LiquidGlassCard(
        borderRadius: borderRadius,
        rimAngleRad: rimAngleRad,
        rimIntensity: rimIntensity,
        frostStrength: frostStrength,
        padding: padding,
        interactive: onTap != null,
        onTap: onTap,
        semanticsLabel: semanticsLabel,
        child: child,
      );
    }

    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final prism.SurfaceLevel nextLevel = level ?? context.raisedSurfaceLevel;
    final bool overWallpaper = LunaBackdropStyle.hasWallpaperOf(context);
    final Color fill = selected && fillsSelection
        ? scheme.primary
        : tonalFillOf(
            context,
            level: nextLevel,
            overWallpaper: overWallpaper,
          );
    final BorderSide side =
        borderSide ??
        (selected
            ? BorderSide(
                color: LunaColors.accentOnFill(scheme.primary, fill),
                width: 1.8,
              )
            : overWallpaper
            ? BorderSide(
                color: scheme.outlineVariant.withValues(alpha: 0.38),
                width: 0.65,
              )
            : BorderSide.none);
    final RoundedSuperellipseBorder shape = prism.AppShape.all(borderRadius);
    final EdgeInsets resolvedPadding = padding.resolve(
      Directionality.of(context),
    );
    final Widget body = prism.SurfaceScope(level: nextLevel, child: child);

    final Widget surface = prism.PressSurface(
      fill: fill,
      shape: shape,
      side: side,
      padding: resolvedPadding,
      selected: selected,
      inert: onTap == null,
      showsHover: onTap != null,
      clipsChild: clipsChild,
      onPressed: onTap == null
          ? null
          : () {
              HapticFeedback.selectionClick();
              onTap!();
            },
      child: body,
    );

    if (semanticsLabel != null) {
      return Semantics(
        button: onTap != null,
        selected: selected,
        label: semanticsLabel,
        child: surface,
      );
    }
    return surface;
  }
}

/// Tactile `prism_ui` switch wrapper with consistent selection haptic feedback.
class LunaPrismSwitch extends StatelessWidget {
  const LunaPrismSwitch({
    super.key,
    required this.value,
    required this.onChanged,
    this.semanticLabel,
  });

  final bool value;
  final ValueChanged<bool>? onChanged;
  final String? semanticLabel;

  @override
  Widget build(BuildContext context) {
    return prism.Switch(
      value: value,
      semanticLabel: semanticLabel,
      onChanged: onChanged == null
          ? null
          : (bool next) {
              HapticFeedback.selectionClick();
              onChanged!(next);
            },
    );
  }
}

/// Tactile `prism_ui` segmented control wrapper with selection haptics.
class LunaPrismSegmentedControl<T> extends StatelessWidget {
  const LunaPrismSegmentedControl({
    super.key,
    required this.segments,
    required this.value,
    required this.onChanged,
  });

  final List<(T, String)> segments;
  final T value;
  final ValueChanged<T> onChanged;

  @override
  Widget build(BuildContext context) {
    return prism.SegmentedControl<T>(
      segments: segments,
      value: value,
      onChanged: (T next) {
        HapticFeedback.selectionClick();
        onChanged(next);
      },
    );
  }
}

/// Option descriptor for [LunaPrismOptionButton].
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
  final prism_icons.Glyph? glyph;
}

/// In-place morphing popup option selector powered by `prism_ui`'s
/// [prism.PopupAnchor], [prism.PopupMenu], and [prism.PopupValueText].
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
                prism_icons.Glyphs.picker,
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

/// Presents a spring-physics snapping bottom sheet backed by `prism_ui`'s
/// [prism.SnapSheetRoute].
Future<T?> showLunaPrismSnapSheet<T>({
  required BuildContext context,
  required prism.SnapSheetBuilder builder,
  List<double> detents = prism.snapSheetDetents,
  bool fitsContent = true,
}) {
  final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
  return Navigator.of(context).push<T>(
    prism.SnapSheetRoute<T>(
      builder: builder,
      detents: detents,
      fitsContent: fitsContent,
      sheetBarrierColor: scheme.modalScrim,
      barrierLabel: prism.UiLocalizations.of(context).close,
    ),
  );
}
