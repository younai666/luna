import 'dart:async';
import 'dart:collection';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:prism_ui/icons/icons.dart' as prism_icons;

part 'controls/luna_prism_switch.dart';
part 'controls/luna_prism_controls.dart';

/// Resolves the localized close label without asserting when a standalone test
/// omits [prism.UiLocalizations].
String lunaCloseLabelOf(BuildContext context) =>
    Localizations.of<prism.UiLocalizations>(
      context,
      prism.UiLocalizations,
    )?.close ??
    '关闭';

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
    this.shadows,
    this.clipsChild = true,
    this.rimAngleRad = 0.0,
    this.rimIntensity = 0.64,
    this.frostStrength = 0.40,
    this.overlayStyle = LiquidGlassOverlayStyle.none,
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
  final List<BoxShadow>? shadows;
  final bool clipsChild;
  final double rimAngleRad;
  final double rimIntensity;
  final double frostStrength;
  final LiquidGlassOverlayStyle overlayStyle;
  final String? semanticsLabel;

  static const int _shapeCacheLimit = 32;
  static final LinkedHashMap<double, RoundedSuperellipseBorder> _shapeCache =
      LinkedHashMap<double, RoundedSuperellipseBorder>();

  static RoundedSuperellipseBorder _cachedShape(double radius) {
    final hit = _shapeCache.remove(radius);
    if (hit != null) {
      _shapeCache[radius] = hit;
      return hit;
    }
    final shape = prism.AppShape.all(radius);
    _shapeCache[radius] = shape;
    if (_shapeCache.length > _shapeCacheLimit) {
      _shapeCache.remove(_shapeCache.keys.first);
    }
    return shape;
  }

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

  /// Standard floating tonal fill shared by docks, top pills, islands, and toasts.
  static Color floatingFillOf(
    BuildContext context, {
    bool? overWallpaper,
    bool emphasized = false,
  }) {
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    if (emphasized) return scheme.errorContainer;
    final Color base = prism.SurfaceLevel.floatingOf(scheme).colorOf(scheme);
    final bool wallpaper =
        overWallpaper ?? LunaBackdropStyle.hasWallpaperOf(context);
    if (!wallpaper) return base;
    return base.withValues(
      alpha: scheme.brightness == Brightness.dark ? 0.86 : 0.90,
    );
  }

  static Widget wrapTheme(
    LunaResolvedTheme resolved,
    Widget child, {
    Color? backdrop,
    bool? adaptiveGlass,
  }) => LunaThemeScope(
    resolved: resolved,
    child: prism.Theme(
      data: resolved.prismTheme,
      child: adaptiveGlass == null
          ? child
          : LunaBackdropStyle(
              solidColor: backdrop,
              adaptiveGlass: adaptiveGlass,
              child: child,
            ),
    ),
  );

  static bool isStandardOf(BuildContext context) =>
      LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;

  static Color accentOf(BuildContext context) => isStandardOf(context)
      ? prism.Theme.of(context).colorScheme.primary
      : Theme.of(context).colorScheme.primary;

  static Color onAccentOf(BuildContext context) {
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    return isStandardOf(context)
        ? scheme.onPrimary
        : LunaColors.onFill(Theme.of(context).colorScheme.primary);
  }

  static Color fieldFillOf(
    BuildContext context, {
    double glassAlpha = 0.08,
  }) {
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    if (!isStandardOf(context)) {
      return LunaBackdropStyle.glassForegroundOf(
        context,
      ).withValues(alpha: glassAlpha);
    }
    return scheme.brightness == Brightness.dark
        ? scheme.surfaceContainerHighest
        : scheme.surfaceContainerHigh;
  }

  /// Shared dual-material rounded input decoration (zero-shader in `standard`).
  static InputDecoration inputDecoration(
    BuildContext context, {
    EdgeInsetsGeometry contentPadding = const EdgeInsets.symmetric(
      horizontal: 13,
      vertical: 12,
    ),
    String? hintText,
    TextStyle? hintStyle,
    double glassAlpha = 0.08,
  }) {
    final bool isStandard = isStandardOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final OutlineInputBorder idleBorder = OutlineInputBorder(
      borderRadius: BorderRadius.circular(prism.AppCorner.lg),
      borderSide: isStandard
          ? BorderSide(
              color: scheme.outlineVariant.withValues(alpha: 0.45),
              width: 0.8,
            )
          : BorderSide.none,
    );
    final OutlineInputBorder focusedBorder = OutlineInputBorder(
      borderRadius: BorderRadius.circular(prism.AppCorner.lg),
      borderSide: BorderSide(color: accentOf(context), width: 1.4),
    );
    return InputDecoration(
      isDense: true,
      filled: true,
      fillColor: fieldFillOf(context, glassAlpha: glassAlpha),
      contentPadding: contentPadding,
      hintText: hintText,
      hintStyle: hintStyle,
      border: idleBorder,
      enabledBorder: idleBorder,
      focusedBorder: focusedBorder,
    );
  }

  /// Shared floating dialog/menu card shell (zero-shader tonal [LunaSurface] in
  /// `standard` mode, frosted [LiquidGlassCard] in `liquid_glass` mode).
  static Widget floatingPanel(
    BuildContext context, {
    Key? key,
    required Widget child,
    EdgeInsetsGeometry padding = EdgeInsets.zero,
    double standardRadius = prism.AppCorner.xxl,
    double glassRadius = 26,
    double frostStrength = 0.44,
    double rimIntensity = 0.62,
    double rimAngleRad = 0.0,
    double? accentTint,
    LiquidGlassOverlayStyle overlayStyle = LiquidGlassOverlayStyle.frosted,
  }) {
    if (isStandardOf(context)) {
      return LunaSurface(
        key: key,
        level: prism.SurfaceLevel.floatingOf(
          prism.Theme.of(context).colorScheme,
        ),
        borderRadius: standardRadius,
        borderSide: floatingBorderSideOf(context, alwaysOnPureBlack: true),
        shadows: floatingShadowsOf(context, prominent: true),
        padding: padding,
        child: child,
      );
    }
    return LiquidGlassCard(
      key: key,
      overlayStyle: overlayStyle,
      borderRadius: glassRadius,
      frostStrength: frostStrength,
      rimIntensity: rimIntensity,
      rimAngleRad: rimAngleRad,
      accentTint: accentTint ?? 0.08,
      padding: padding,
      child: child,
    );
  }

  /// Subtle hairline border applied on floating surfaces when over wallpapers,
  /// emphasized, or requested on pure-black OLED surfaces for clean separation.
  static BorderSide floatingBorderSideOf(
    BuildContext context, {
    bool? overWallpaper,
    bool emphasized = false,
    bool alwaysOnPureBlack = false,
  }) {
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final bool dark = scheme.brightness == Brightness.dark;
    if (emphasized) {
      return BorderSide(
        color: scheme.error.withValues(alpha: dark ? 0.42 : 0.32),
        width: 0.7,
      );
    }
    final bool wallpaper =
        overWallpaper ?? LunaBackdropStyle.hasWallpaperOf(context);
    final bool pureBlack =
        alwaysOnPureBlack && LunaThemeScope.maybeOf(context)?.pureBlack == true;
    if (!wallpaper && !pureBlack) return BorderSide.none;
    return BorderSide(
      color: scheme.outlineVariant.withValues(alpha: dark ? 0.36 : 0.28),
      width: 0.65,
    );
  }

  /// Crisp elevation shadows for floating pills, islands, and docks in standard mode.
  static List<BoxShadow> floatingShadowsOf(
    BuildContext context, {
    bool prominent = false,
  }) {
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final bool dark = scheme.brightness == Brightness.dark;
    if (prominent) {
      return <BoxShadow>[
        BoxShadow(
          color: scheme.shadow.withValues(alpha: dark ? 0.36 : 0.12),
          blurRadius: 24.0,
          offset: const Offset(0.0, 8.0),
        ),
        BoxShadow(
          color: scheme.shadow.withValues(alpha: dark ? 0.18 : 0.05),
          blurRadius: 5.0,
          offset: const Offset(0.0, 2.0),
        ),
      ];
    }
    return <BoxShadow>[
      BoxShadow(
        color: scheme.shadow.withValues(alpha: dark ? 0.26 : 0.08),
        blurRadius: 12.0,
        offset: const Offset(0.0, 3.0),
      ),
    ];
  }

  @override
  Widget build(BuildContext context) {
    final LunaSurfaceStyle style = LunaThemeScope.surfaceStyleOf(context);
    if (style == LunaSurfaceStyle.liquidGlass) {
      final Widget card = LiquidGlassCard(
        borderRadius: borderRadius,
        rimAngleRad: rimAngleRad,
        rimIntensity: rimIntensity,
        frostStrength: frostStrength,
        overlayStyle: overlayStyle,
        padding: padding,
        interactive: onTap != null,
        onTap: onTap,
        semanticsLabel: semanticsLabel,
        child: child,
      );
      if (!selected && borderSide == null) return card;
      final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
      final BorderSide side =
          borderSide ??
          BorderSide(
            color: LunaColors.accentOnGlass(context, scheme.primary),
            width: 1.8,
          );
      return Stack(
        children: <Widget>[
          card,
          Positioned.fill(
            child: IgnorePointer(
              child: DecoratedBox(
                decoration: ShapeDecoration(
                  shape: _cachedShape(borderRadius).copyWith(side: side),
                ),
              ),
            ),
          ),
        ],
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
    final RoundedSuperellipseBorder shape = _cachedShape(borderRadius);
    final EdgeInsets resolvedPadding = padding.resolve(
      Directionality.of(context),
    );
    final Widget body = prism.SurfaceScope(level: nextLevel, child: child);

    Widget surface;
    if (onTap == null) {
      final RoundedSuperellipseBorder borderedShape = shape.copyWith(
        side: side,
      );
      Widget inner = resolvedPadding == EdgeInsets.zero
          ? body
          : Padding(padding: resolvedPadding, child: body);
      if (clipsChild) {
        inner = ClipPath(
          clipper: ShapeBorderClipper(shape: shape),
          child: inner,
        );
      }
      surface = DecoratedBox(
        decoration: ShapeDecoration(
          color: fill,
          shape: borderedShape,
          shadows: shadows,
        ),
        child: inner,
      );
    } else {
      surface = prism.PressSurface(
        fill: fill,
        shape: shape,
        side: side,
        padding: resolvedPadding,
        selected: selected,
        inert: false,
        showsHover: true,
        clipsChild: clipsChild,
        onPressed: () {
          HapticFeedback.selectionClick();
          onTap!();
        },
        child: body,
      );
      if (shadows != null && shadows!.isNotEmpty) {
        surface = DecoratedBox(
          decoration: ShapeDecoration(shape: shape, shadows: shadows),
          child: surface,
        );
      }
    }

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

