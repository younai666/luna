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

/// Tactile switch wrapper with consistent selection haptic feedback.
///
/// - In `standard` mode: keeps `prism.Switch`'s signature Apple-like jelly
///   physics (`easeOutBack` 300ms settle, `34×22dp` mid-travel pill stretch,
///   `40dp` lifted press thumb with soft shadow and `200ms` release linger)
///   while softening the off-state with a subtle `1.1dp` rim and clean white
///   thumb for effortless ON/OFF clarity.
/// - In `liquid_glass` mode: delegates to `prism_ui`'s [prism.Switch] to keep
///   its refractive lens thumb lift physics.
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
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final ValueChanged<bool>? handler = onChanged == null
        ? null
        : (bool next) {
            HapticFeedback.selectionClick();
            onChanged!(next);
          };
    if (!isStandard) {
      return prism.Switch(
        value: value,
        semanticLabel: semanticLabel,
        onChanged: handler,
      );
    }
    return _LunaAppleSwitch(
      value: value,
      semanticLabel: semanticLabel,
      onChanged: handler,
    );
  }
}

class _LunaAppleSwitch extends StatefulWidget {
  const _LunaAppleSwitch({
    required this.value,
    required this.onChanged,
    this.semanticLabel,
  });

  final bool value;
  final ValueChanged<bool>? onChanged;
  final String? semanticLabel;

  static const double trackWidth = 52.0;
  static const double trackHeight = 32.0;
  static const double _inset = 4.0;
  static const double _thumb = 24.0;
  static const Size _midThumb = Size(34.0, 22.0);
  static const double _heldThumb = 40.0;
  static const Offset _heldStretch = Offset(10.0, -2.0);
  static const double _offRimWidth = 1.1;
  static const Duration _toggleDuration = Duration(milliseconds: 300);
  static const Duration _pressDuration = Duration(milliseconds: 150);
  static const Duration _tapLift = Duration(milliseconds: 200);

  @override
  State<_LunaAppleSwitch> createState() => _LunaAppleSwitchState();
}

class _LunaAppleSwitchState extends State<_LunaAppleSwitch>
    with TickerProviderStateMixin {
  late final AnimationController _toggle = AnimationController(
    vsync: this,
    duration: _LunaAppleSwitch._toggleDuration,
    value: widget.value ? 1.0 : 0.0,
  );
  late final CurvedAnimation _position = CurvedAnimation(
    parent: _toggle,
    curve: Curves.easeOutBack,
    reverseCurve: Curves.easeOutBack.flipped,
  );
  late final AnimationController _pressController = AnimationController(
    vsync: this,
    duration: _LunaAppleSwitch._pressDuration,
  );
  late final CurvedAnimation _press = CurvedAnimation(
    parent: _pressController,
    curve: Curves.easeOutCubic,
  );
  late final Listenable _motion = Listenable.merge(<Listenable>[
    _position,
    _press,
  ]);

  Timer? _tapLiftTimer;
  bool _dragging = false;
  bool _focused = false;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _toggle.duration = context.motionDuration(_LunaAppleSwitch._toggleDuration);
    _pressController.duration = context.motionDuration(
      _LunaAppleSwitch._pressDuration,
    );
  }

  @override
  void didUpdateWidget(covariant _LunaAppleSwitch oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.value != widget.value) {
      if (_toggle.isDismissed || _toggle.isCompleted) {
        _position
          ..curve = Curves.easeOutBack
          ..reverseCurve = Curves.easeOutBack.flipped;
      }
      final bool across = (_toggle.value - (widget.value ? 1.0 : 0.0)).abs() > 0.5;
      if (across && widget.onChanged != null) {
        _liftAcross();
      }
      _settle();
    }
  }

  @override
  void dispose() {
    _tapLiftTimer?.cancel();
    _position.dispose();
    _press.dispose();
    _toggle.dispose();
    _pressController.dispose();
    super.dispose();
  }

  void _settle() => widget.value ? _toggle.forward() : _toggle.reverse();

  void _flip() => widget.onChanged?.call(!widget.value);

  void _handlePress() {
    _tapLiftTimer?.cancel();
    _pressController.forward();
  }

  void _liftAcross() {
    _handlePress();
    _tapLiftTimer = Timer(
      context.motionDuration(_LunaAppleSwitch._tapLift),
      _pressController.reverse,
    );
  }

  void _handleDragStart() {
    _handlePress();
    _dragging = true;
    _position
      ..curve = Curves.linear
      ..reverseCurve = Curves.linear;
  }

  void _handleDrag(double dx) {
    final bool rtl = Directionality.of(context) == TextDirection.rtl;
    _toggle.value +=
        (rtl ? -dx : dx) /
        (_LunaAppleSwitch.trackWidth - _LunaAppleSwitch.trackHeight);
  }

  void _handleRelease() {
    if (!_dragging) {
      _flip();
      _liftAcross();
      return;
    }
    _pressController.reverse();
    _dragging = false;
    if ((_toggle.value >= 0.5) == widget.value) {
      _settle();
      return;
    }
    _flip();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _settle();
    });
  }

  void _handleCancel() {
    _pressController.reverse();
    if (_dragging) {
      _dragging = false;
      _settle();
    }
  }

  Rect _thumbIn(Rect track, bool rtl) {
    final double on = _toggle.value.clamp(0.0, 1.0);
    final double stretch = math.sin(math.pi * on);
    final Size size = Size.lerp(
      Size.lerp(
        const Size.square(_LunaAppleSwitch._thumb),
        _LunaAppleSwitch._midThumb,
        stretch,
      ),
      const Size.square(_LunaAppleSwitch._heldThumb) +
          _LunaAppleSwitch._heldStretch * stretch,
      _press.value,
    )!;
    final double along =
        track.height * 0.5 + (track.width - track.height) * _position.value;
    return Rect.fromCenter(
      center: Offset(
        rtl ? track.right - along : track.left + along,
        track.center.dy,
      ),
      width: size.width,
      height: size.height,
    );
  }

  Widget _buildParts(BuildContext context, Size size) {
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final bool isDark = scheme.brightness == Brightness.dark;
    final bool enabled = widget.onChanged != null;
    final bool rtl = Directionality.of(context) == TextDirection.rtl;
    final double on = _toggle.value.clamp(0.0, 1.0);
    final double lift = _press.value;
    final Rect track = Rect.fromCenter(
      center: size.center(Offset.zero),
      width: _LunaAppleSwitch.trackWidth,
      height: _LunaAppleSwitch.trackHeight,
    );

    final Color offTrack = isDark
        ? scheme.surfaceContainerHighest.withValues(alpha: 0.90)
        : scheme.surfaceContainerHighest.withValues(alpha: 0.72);
    final Color trackColor = enabled
        ? Color.lerp(offTrack, scheme.primary, on)!
        : Color.lerp(
            scheme.surfaceContainerHighest.withValues(alpha: 0.12),
            scheme.onSurface.withValues(alpha: 0.12),
            on,
          )!;
    final double rimWidth = _LunaAppleSwitch._offRimWidth * (1.0 - on);
    final Color rimColor = enabled
        ? scheme.outlineVariant.withValues(alpha: isDark ? 0.55 : 0.70)
        : scheme.onSurface.withValues(alpha: 0.12);

    final Color offThumb = isDark
        ? scheme.onSurface.withValues(alpha: 0.86)
        : Colors.white;
    final Color thumbColor = enabled
        ? Color.lerp(offThumb, scheme.onPrimary, on)!
        : Color.lerp(
            scheme.onSurface.withValues(alpha: 0.38),
            scheme.surface,
            on,
          )!;
    final Color thumbFill = Color.lerp(thumbColor, Colors.white, lift)!;

    final double restShadowAlpha = isDark ? 0.24 : 0.13;
    final List<BoxShadow> thumbShadows = <BoxShadow>[
      BoxShadow(
        color: scheme.shadow.withValues(
          alpha: restShadowAlpha + (0.20 - restShadowAlpha) * lift,
        ),
        offset: Offset(0.0, 1.2 + 0.8 * lift),
        blurRadius: 3.5 + 2.5 * lift,
      ),
    ];

    return Stack(
      clipBehavior: Clip.none,
      children: <Widget>[
        Positioned.fromRect(
          rect: track,
          child: DecoratedBox(
            decoration: ShapeDecoration(
              color: trackColor,
              shape: prism.AppShape.full.copyWith(
                side: rimWidth > 0.05
                    ? BorderSide(color: rimColor, width: rimWidth)
                    : BorderSide.none,
              ),
            ),
          ),
        ),
        Positioned.fromRect(
          rect: _thumbIn(track, rtl),
          child: DecoratedBox(
            decoration: ShapeDecoration(
              color: thumbFill,
              shape: prism.AppShape.full,
              shadows: thumbShadows,
            ),
          ),
        ),
        if (_focused)
          Positioned.fromRect(
            rect: track,
            child: DecoratedBox(
              decoration: ShapeDecoration(
                shape: prism.AppShape.full.copyWith(
                  side: BorderSide(color: scheme.primary, width: 2.0),
                ),
              ),
            ),
          ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final bool enabled = widget.onChanged != null;
    final Size size = Size(
      _LunaAppleSwitch.trackWidth + _LunaAppleSwitch._inset * 2.0,
      Theme.of(context).materialTapTargetSize ==
              MaterialTapTargetSize.shrinkWrap
          ? 40.0
          : kMinInteractiveDimension,
    );
    return Semantics(
      label: widget.semanticLabel,
      toggled: widget.value,
      enabled: enabled,
      onTap: enabled ? _flip : null,
      child: FocusableActionDetector(
        enabled: enabled,
        mouseCursor: enabled ? SystemMouseCursors.click : MouseCursor.defer,
        onShowFocusHighlight: (bool value) => setState(() => _focused = value),
        actions: <Type, Action<Intent>>{
          ActivateIntent: CallbackAction<ActivateIntent>(
            onInvoke: (_) => _flip(),
          ),
        },
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          excludeFromSemantics: true,
          onHorizontalDragStart: enabled ? (_) => _handleDragStart() : null,
          onHorizontalDragUpdate: enabled
              ? (DragUpdateDetails details) =>
                    _handleDrag(details.primaryDelta ?? 0.0)
              : null,
          onHorizontalDragEnd: enabled ? (_) => _handleRelease() : null,
          onHorizontalDragCancel: enabled ? _handleCancel : null,
          child: enabled
              ? GestureDetector(
                  excludeFromSemantics: true,
                  onTapDown: (_) => _handlePress(),
                  onTap: _handleRelease,
                  onTapCancel: _handleCancel,
                  child: SizedBox.fromSize(
                    size: size,
                    child: AnimatedBuilder(
                      animation: _motion,
                      builder: (BuildContext context, _) =>
                          _buildParts(context, size),
                    ),
                  ),
                )
              : SizedBox.fromSize(
                  size: size,
                  child: AnimatedBuilder(
                    animation: _motion,
                    builder: (BuildContext context, _) =>
                        _buildParts(context, size),
                  ),
                ),
        ),
      ),
    );
  }
}

/// Tactile `prism_ui` segmented control wrapper with selection haptics.
///
/// Directly delegates to [prism.SegmentedControl] for exclusive selection, and
/// mirrors its exact pill geometry & [prism.PressSurface] motion when
/// [allowDeselect] or a compact [height] is requested (e.g., optional gender).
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

/// Material Design 3 calibrated drag handle (`32×4dp`, subtle opacity,
/// generous vertical breathing room) replacing `prism.SheetDragHandle`.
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

/// Dual-material content shell placed inside [showLunaPrismSnapSheet] so both
/// Material You standard and optional `liquid_glass` modes share one spring
/// drag-to-dismiss sheet with crisp drag handle & safe-area spacing.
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

/// Shared pill-shaped dialog action button backed by [prism.PressSurface].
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

/// Opens a `prism_ui` spring-animated contextual [prism.PopupMenu] anchored to
/// a global touch point or bounding rect while keeping [avoidRect] clear.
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
