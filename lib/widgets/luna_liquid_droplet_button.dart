import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/services.dart';

import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_surface.dart';

double _dropletContentOpacity(double progress) => Curves.easeOutCubic.transform(
  ((progress.clamp(0.0, 1.0) - 0.16) / 0.46).clamp(0.0, 1.0),
);

/// Top-right circular Liquid Glass trigger button that seamlessly morphs a
/// genuine Impeller metaball (`sminK`) Liquid Glass dropdown island directly
/// out of itself — and smoothly retracts it back inside — with zero fullscreen
/// dimming and zero double-refraction over the trigger icon.
///
/// Mirrors [LiquidGlassInputBar]'s exact single-surface metaball architecture:
/// while open, the inline circle button yields (`Visibility(visible: false,
/// maintainSize: true)`) to a single unified [LiquidGlassBackdrop] in the root
/// [Overlay] so the trigger circle (`barRect`), the liquid water neck
/// (`sminK`), and the emerging crystal island (`menuRect`) are rendered in one
/// continuous GPU pass with the button icon painted cleanly on top.
class LunaLiquidDropletButton<T> extends StatefulWidget {
  const LunaLiquidDropletButton({
    super.key,
    required this.iconBuilder,
    required this.actionsBuilder,
    required this.onSelected,
    this.buttonKey,
    this.menuKey,
    this.semanticsLabel,
    this.size = 44.0,
    this.menuWidth = 172.0,
    this.rimIntensity = 0.72,
    this.rimAngleRad = 0.48,
    this.rotateIconOnOpen = false,
    this.enabled = true,
  });

  final Widget Function(BuildContext context, Color color) iconBuilder;
  final List<LunaFluidMenuAction<T>> Function(BuildContext context)
  actionsBuilder;
  final ValueChanged<T> onSelected;
  final Key? buttonKey;
  final Key? menuKey;
  final String? semanticsLabel;
  final double size;
  final double menuWidth;
  final double rimIntensity;
  final double rimAngleRad;
  final bool rotateIconOnOpen;
  final bool enabled;

  @override
  State<LunaLiquidDropletButton<T>> createState() =>
      _LunaLiquidDropletButtonState<T>();
}

class _LunaLiquidDropletButtonState<T> extends State<LunaLiquidDropletButton<T>>
    with
        TickerProviderStateMixin,
        LiquidGlassShaderState<LunaLiquidDropletButton<T>> {
  static const SpringDescription _openSpring = SpringDescription(
    mass: 1.0,
    stiffness: 320.0,
    damping: 24.5,
  );
  static const SpringDescription _closeSpring = SpringDescription(
    mass: 1.0,
    stiffness: 430.0,
    damping: 32.0,
  );
  static const Tolerance _springTolerance = Tolerance(
    distance: 0.004,
    velocity: 0.02,
  );
  static const double _menuGap = 10.0;
  static const double _menuRadius = 24.0;
  static const double _bleed = 22.0;

  final GlobalKey _anchorKey = GlobalKey();
  late final AnimationController _progress =
      AnimationController.unbounded(vsync: this, value: 0.0)
        ..addListener(_onProgressTick);
  late final Animation<double> _contentOpacity = _progress.drive(
    const Animatable<double>.fromCallback(_dropletContentOpacity),
  );
  late final AnimationController _ripple = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 520),
  );
  late final Listenable _glassRepaint = Listenable.merge(<Listenable>[
    _progress,
    _ripple,
  ]);

  OverlayEntry? _overlayEntry;
  LocalHistoryEntry? _historyEntry;
  ModalRoute<dynamic>? _historyRoute;
  bool _overlayMounted = false;
  bool _isOpen = false;
  int _animGen = 0;

  Rect _anchorGlobal = Rect.zero;
  Rect _menuGlobal = Rect.zero;
  Rect _hostRect = Rect.zero;
  Color? _capturedBackdrop;
  bool _capturedAdaptive = true;
  List<LunaFluidMenuAction<T>> _activeActions = const [];

  @override
  void dispose() {
    _removeHistoryEntry(notifyRoute: false);
    _removeOverlay();
    _progress.dispose();
    _ripple.dispose();
    super.dispose();
  }

  void _onProgressTick() {
    // Only mark overlay dirty when needed; LiquidGlassBackdrop listens directly
    // to `_glassRepaint` for 120fps shader updates without rebuilding widgets.
  }

  void _removeOverlay() {
    _overlayEntry?.remove();
    _overlayEntry = null;
    _overlayMounted = false;
  }

  void _removeHistoryEntry({required bool notifyRoute}) {
    final LocalHistoryEntry? entry = _historyEntry;
    final ModalRoute<dynamic>? route = _historyRoute;
    _historyEntry = null;
    _historyRoute = null;
    if (entry != null && notifyRoute && route != null) {
      route.removeLocalHistoryEntry(entry);
    }
  }

  void _toggle() {
    if (!widget.enabled) return;
    if (_isOpen) {
      _close();
    } else {
      _open();
    }
  }

  void _open() {
    final BuildContext? anchorCtx = _anchorKey.currentContext;
    final RenderObject? box = anchorCtx?.findRenderObject();
    if (box is! RenderBox || !box.hasSize || anchorCtx == null) return;

    final List<LunaFluidMenuAction<T>> actions = widget.actionsBuilder(
      anchorCtx,
    );
    if (actions.isEmpty) return;

    final OverlayState? overlay = Overlay.maybeOf(
      anchorCtx,
      rootOverlay: true,
    );
    if (overlay == null) return;

    final Size viewport = MediaQuery.sizeOf(anchorCtx);
    final EdgeInsets safe = MediaQuery.paddingOf(anchorCtx);
    final Rect anchorGlobal = box.localToGlobal(Offset.zero) & box.size;
    final double menuHeight = actions.length * 48.0 + (actions.length - 1);
    final double width = math.min(viewport.width - 32.0, widget.menuWidth);
    final double left = (anchorGlobal.right - width).clamp(
      safe.left + 16.0,
      math.max(safe.left + 16.0, viewport.width - safe.right - width - 16.0),
    );
    final double maxTop = math.max(
      safe.top + _menuGap,
      viewport.height - safe.bottom - menuHeight - _menuGap,
    );
    final double top = (anchorGlobal.bottom + _menuGap).clamp(
      safe.top + _menuGap,
      maxTop,
    );

    _anchorGlobal = anchorGlobal;
    _menuGlobal = Rect.fromLTWH(left, top, width, menuHeight);
    _hostRect = _anchorGlobal.expandToInclude(_menuGlobal).inflate(_bleed);
    _capturedBackdrop = LunaBackdropStyle.solidColorOf(anchorCtx);
    _capturedAdaptive =
        LunaBackdropStyle.glassToneOf(anchorCtx) != LunaGlassTone.darkOverLight;
    _activeActions = actions;

    if (!_overlayMounted) {
      _overlayEntry = OverlayEntry(builder: _buildOverlay);
      overlay.insert(_overlayEntry!);
      _overlayMounted = true;
      final ModalRoute<dynamic>? route = ModalRoute.of(anchorCtx);
      if (route != null) {
        final LocalHistoryEntry entry = LocalHistoryEntry(
          onRemove: () {
            _historyEntry = null;
            _historyRoute = null;
            if (mounted && _isOpen) {
              _close(fromBack: true);
            }
          },
        );
        _historyEntry = entry;
        _historyRoute = route;
        route.addLocalHistoryEntry(entry);
      }
    } else {
      _overlayEntry?.markNeedsBuild();
    }

    setState(() => _isOpen = true);
    final int gen = ++_animGen;
    final bool disable = MediaQuery.disableAnimationsOf(anchorCtx);
    if (disable) {
      _progress.value = 1.0;
      return;
    }
    _ripple.forward(from: 0.0);
    final double start = _progress.value.clamp(0.0, 1.06);
    _progress
        .animateWith(
          SpringSimulation(
            _openSpring,
            start,
            1.0,
            1.2,
            tolerance: _springTolerance,
          ),
        )
        .whenComplete(() {
          if (mounted &&
              gen == _animGen &&
              _isOpen &&
              !_progress.isAnimating &&
              (_progress.value - 1.0).abs() < 0.02) {
            _progress.value = 1.0;
          }
        });
  }

  void _close({T? selectedValue, bool fromBack = false}) {
    if (!_isOpen && !_overlayMounted) return;
    if (!fromBack) {
      _removeHistoryEntry(notifyRoute: true);
    }
    _isOpen = false;
    _overlayEntry?.markNeedsBuild();

    final int gen = ++_animGen;
    final bool disable = mounted && MediaQuery.disableAnimationsOf(context);
    void finishClose() {
      if (!mounted || gen != _animGen || _isOpen) return;
      _progress.value = 0.0;
      _removeOverlay();
      setState(() {});
      if (selectedValue != null) {
        widget.onSelected(selectedValue);
      }
    }

    if (disable) {
      finishClose();
      return;
    }

    final double start = _progress.value.clamp(0.0, 1.06);
    _progress
        .animateWith(
          SpringSimulation(
            _closeSpring,
            start,
            0.0,
            -1.4,
            tolerance: _springTolerance,
          ),
        )
        .whenComplete(finishClose);
  }

  Rect _resolveLocalMenuRect(double progress) {
    final Rect localAnchor = _anchorGlobal.shift(-_hostRect.topLeft);
    final Rect localMenu = _menuGlobal.shift(-_hostRect.topLeft);
    final double rawT = progress.clamp(0.0, 1.06);
    if (rawT <= 0.0005) {
      return Rect.fromCenter(
        center: localAnchor.center,
        width: 24.0,
        height: 24.0,
      );
    }
    final double clampedT = rawT.clamp(0.0, 1.0);
    final double sizeT = Curves.easeOutCubic.transform(
      (clampedT / 0.85).clamp(0.0, 1.0),
    );
    final double width = ui.lerpDouble(28.0, localMenu.width, sizeT)!;
    final double height = ui.lerpDouble(28.0, localMenu.height, sizeT)!;
    final double right = ui.lerpDouble(
      localAnchor.right - 8.0,
      localMenu.right,
      sizeT,
    )!;
    final double centerY = ui.lerpDouble(
      localAnchor.center.dy,
      localMenu.center.dy,
      rawT,
    )!;
    return Rect.fromCenter(
      center: Offset(right - width * 0.5, centerY),
      width: width,
      height: height,
    );
  }

  LiquidGlassGeometry _resolveGlassGeometry(Size _) {
    final Rect localAnchor = _anchorGlobal.shift(-_hostRect.topLeft);
    final double rawT = _progress.value.clamp(0.0, 1.06);
    final double clampedT = rawT.clamp(0.0, 1.0);
    final Rect menuRect = _resolveLocalMenuRect(rawT);
    final double rippleT = _ripple.value.clamp(0.0, 1.0);
    final double rippleEnv = (rippleT > 0.001 && rippleT < 0.999)
        ? math.sin(rippleT * math.pi) * math.exp(-rippleT * 2.2)
        : 0.0;

    if (rawT <= 0.0005) {
      return LiquidGlassGeometry(
        barRect: localAnchor,
        barRadius: localAnchor.height * 0.5,
        menuRect: menuRect,
        menuRadius: 12.0,
        menuVisibility: 0.0,
        sminK: 0.0,
        touchLocal: localAnchor.center,
        ripple: rippleEnv * 0.65,
        rimIntensity: widget.rimIntensity,
        frostStrength: 0.26,
        rimAngleRad: widget.rimAngleRad,
        accentTint: 0.0,
      );
    }

    final double sizeT = Curves.easeOutCubic.transform(
      (clampedT / 0.85).clamp(0.0, 1.0),
    );
    final double menuRadius = math.min(
      ui.lerpDouble(14.0, _menuRadius, sizeT)!,
      math.min(menuRect.width, menuRect.height) * 0.5,
    );

    // Exact same liquid metaball water-neck profile as LiquidGlassInputBar.
    double sminK = 0.0;
    if (clampedT < 0.70) {
      final double u = clampedT / 0.70;
      sminK = 28.0 * math.sin(u * math.pi);
    }

    return LiquidGlassGeometry(
      barRect: localAnchor,
      barRadius: localAnchor.height * 0.5,
      menuRect: menuRect,
      menuRadius: menuRadius,
      menuVisibility: (clampedT / 0.12).clamp(0.0, 1.0),
      sminK: sminK,
      touchLocal: localAnchor.center,
      timeRadians: rippleT * math.pi * 0.85,
      press: (1.0 - clampedT).clamp(0.0, 1.0) * 0.35,
      ripple: rippleEnv * 0.85,
      rimIntensity: widget.rimIntensity + 0.10,
      frostStrength: 0.26,
      rimAngleRad: widget.rimAngleRad,
      accentTint: 0.0,
    );
  }

  Widget _buildOverlay(BuildContext overlayContext) {
    final Rect localAnchor = _anchorGlobal.shift(-_hostRect.topLeft);
    final Rect localMenu = _menuGlobal.shift(-_hostRect.topLeft);
    final double dpr = MediaQuery.devicePixelRatioOf(overlayContext);

    return Material(
      type: MaterialType.transparency,
      child: LunaBackdropStyle(
        solidColor: _capturedBackdrop,
        adaptiveGlass: _capturedAdaptive,
        child: Builder(
          builder: (context) {
            final Color ink = LunaBackdropStyle.glassForegroundOf(context);
            final bool light =
                LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light;
            final Color danger = light
                ? const Color(0xFF952D45)
                : const Color(0xFFF19CA9);
            final Color disabledInk = ink.withValues(
              alpha: light ? 0.44 : 0.40,
            );

            return Stack(
              fit: StackFit.expand,
              children: <Widget>[
                // Transparent outside-tap dismiss hit target (ZERO screen dimming).
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTap: () => _close(),
                  child: const SizedBox.expand(),
                ),
                // Unified single-pass metaball Liquid Glass surface hosting BOTH
                // the circle trigger button and its flowing glass island!
                Positioned.fromRect(
                  rect: _hostRect,
                  child: LiquidGlassBackdrop(
                    key: widget.menuKey,
                    shader: glassShader,
                    dpr: dpr,
                    geometryBuilder: _resolveGlassGeometry,
                    repaint: _glassRepaint,
                    child: Stack(
                      clipBehavior: Clip.none,
                      children: <Widget>[
                        // 1. Trigger circle icon sitting cleanly ON TOP of barRect
                        // (zero double-refraction or chromatic ghosting!).
                        Positioned.fromRect(
                          rect: localAnchor,
                          child: GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onTap: () {
                              HapticFeedback.selectionClick();
                              _close();
                            },
                            child: Center(
                              child: widget.rotateIconOnOpen
                                  ? AnimatedBuilder(
                                      animation: _progress,
                                      child: widget.iconBuilder(context, ink),
                                      builder: (_, child) => Transform.rotate(
                                        angle:
                                            _progress.value.clamp(0.0, 1.06) *
                                            (math.pi * 0.25),
                                        child: child,
                                      ),
                                    )
                                  : widget.iconBuilder(context, ink),
                            ),
                          ),
                        ),
                        // 2. Menu rows riding smoothly inside the pure
                        // transparent Liquid Glass droplet (ZERO opaque fill!).
                        Positioned.fromRect(
                          rect: localMenu,
                          child: AnimatedBuilder(
                            animation: _progress,
                            child: ClipRRect(
                              borderRadius: BorderRadius.circular(_menuRadius),
                              child: Column(
                                mainAxisSize: MainAxisSize.min,
                                crossAxisAlignment: CrossAxisAlignment.stretch,
                                children: <Widget>[
                                  for (
                                    int i = 0;
                                    i < _activeActions.length;
                                    i++
                                  ) ...[
                                    if (i > 0) const LunaGlassCardDivider(),
                                    LunaFluidMenuRow(
                                      key: _activeActions[i].itemKey,
                                      icon: _activeActions[i].icon(
                                        !_activeActions[i].enabled
                                            ? disabledInk
                                            : (_activeActions[i].destructive
                                                  ? danger
                                                  : ink),
                                      ),
                                      label: _activeActions[i].label,
                                      color: !_activeActions[i].enabled
                                          ? disabledInk
                                          : (_activeActions[i].destructive
                                                ? danger
                                                : ink),
                                      onTap:
                                          (_activeActions[i].enabled &&
                                              _activeActions[i].dismissOnTap)
                                          ? () => _close(
                                              selectedValue:
                                                  _activeActions[i].value,
                                            )
                                          : null,
                                    ),
                                  ],
                                ],
                              ),
                            ),
                            builder: (context, child) {
                              final double rawT = _progress.value.clamp(
                                0.0,
                                1.06,
                              );
                              final double contentOpacity =
                                  _contentOpacity.value;
                              if (contentOpacity <= 0.001 && !_isOpen) {
                                return const SizedBox.shrink();
                              }
                              final Rect current = _resolveLocalMenuRect(rawT);
                              final Offset ride =
                                  current.center - localMenu.center;
                              final double scale =
                                  0.82 + 0.18 * contentOpacity;
                              return IgnorePointer(
                                ignoring: !_isOpen,
                                child: FadeTransition(
                                  opacity: _contentOpacity,
                                  child: Transform(
                                    alignment: Alignment.center,
                                    transform:
                                        Matrix4.diagonal3Values(
                                            scale,
                                            scale,
                                            1.0,
                                          )
                                          ..setTranslationRaw(
                                            ride.dx,
                                            ride.dy,
                                            0.0,
                                          ),
                                    child: child,
                                  ),
                                ),
                              );
                            },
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
    );
  }

  @override
  Widget build(BuildContext context) {
    final Color ink = LunaBackdropStyle.glassForegroundOf(context);
    if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard) {
      return prism.PopupAnchor(
        placement: prism.PopupPlacement.overAnchorEnd,
        targetBuilder: (VoidCallback open) => LiquidGlassCircleButton(
          key: widget.buttonKey,
          size: widget.size,
          rimIntensity: widget.rimIntensity,
          rimAngleRad: widget.rimAngleRad,
          motion: LiquidButtonMotion.composeJelly,
          semanticsLabel: widget.semanticsLabel,
          onTap: () {
            if (!widget.enabled) return;
            open();
          },
          child: widget.iconBuilder(context, ink),
        ),
        popupBuilder: (BuildContext popupContext) {
          final List<LunaFluidMenuAction<T>> actions = widget.actionsBuilder(
            popupContext,
          );
          final prism.ColorScheme scheme = prism.Theme.of(
            popupContext,
          ).colorScheme;
          final Color textInk = scheme.onSurface;
          final Color danger = scheme.error;
          final Color disabledInk = scheme.onSurfaceVariant.withValues(
            alpha: 0.45,
          );
          return SizedBox(
            width: widget.menuWidth,
            child: LunaSurface(
              key: widget.menuKey,
              level: prism.SurfaceLevel.floatingOf(scheme),
              borderRadius: prism.AppCorner.xl,
              borderSide: LunaSurface.floatingBorderSideOf(
                popupContext,
                alwaysOnPureBlack: true,
              ),
              shadows: LunaSurface.floatingShadowsOf(
                popupContext,
                prominent: true,
              ),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  for (int i = 0; i < actions.length; i++) ...[
                    if (i > 0) const LunaGlassCardDivider(),
                    LunaFluidMenuRow(
                      key: actions[i].itemKey,
                      icon: actions[i].icon(
                        !actions[i].enabled
                            ? disabledInk
                            : (actions[i].destructive ? danger : textInk),
                      ),
                      label: actions[i].label,
                      color: !actions[i].enabled
                          ? disabledInk
                          : (actions[i].destructive ? danger : textInk),
                      onTap: (actions[i].enabled && actions[i].dismissOnTap)
                          ? () {
                              Navigator.of(popupContext).pop();
                              widget.onSelected(actions[i].value);
                            }
                          : null,
                    ),
                  ],
                ],
              ),
            ),
          );
        },
      );
    }

    return KeyedSubtree(
      key: _anchorKey,
      child: Visibility(
        visible: !_overlayMounted,
        maintainSize: true,
        maintainAnimation: true,
        maintainState: true,
        child: LiquidGlassCircleButton(
          key: widget.buttonKey,
          size: widget.size,
          rimIntensity: widget.rimIntensity,
          rimAngleRad: widget.rimAngleRad,
          motion: LiquidButtonMotion.composeJelly,
          semanticsLabel: widget.semanticsLabel,
          onTap: _toggle,
          child: widget.iconBuilder(context, ink),
        ),
      ),
    );
  }
}
