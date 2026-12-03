import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_text_measurement.dart';
import 'package:luna/widgets/luna_wallpaper_availability.dart';

class LunaSettingsPage extends StatelessWidget {
  const LunaSettingsPage({
    super.key,
    required this.screenKey,
    required this.controller,
    required this.header,
    required this.children,
    this.repaint,
    this.onBackgroundTap,
    this.bottomPadding = 32.0,
    this.adaptiveGlass = false,
  });

  final Key screenKey;
  final ScrollController controller;
  final LunaGlassPageHeader header;
  final List<Widget> children;
  final Listenable? repaint;
  final VoidCallback? onBackgroundTap;
  final double bottomPadding;
  final bool adaptiveGlass;

  @override
  Widget build(BuildContext context) {
    final safe = MediaQuery.paddingOf(context);
    final list = ListView(
      controller: controller,
      physics: const BouncingScrollPhysics(
        parent: AlwaysScrollableScrollPhysics(),
      ),
      padding: EdgeInsets.fromLTRB(
        16.0,
        safe.top + 82.0,
        16.0,
        safe.bottom + bottomPadding,
      ),
      children: children,
    );
    return Scaffold(
      key: screenKey,
      backgroundColor: LunaColors.pureBlack,
      body: LunaPageBackdrop(
        isChat: false,
        adaptiveGlass: adaptiveGlass,
        child: Stack(
          children: [
            Positioned.fill(
              child: LiquidGlassTransformScope(
                repaint: repaint ?? controller,
                child: onBackgroundTap == null
                    ? list
                    : GestureDetector(
                        behavior: HitTestBehavior.translucent,
                        onTap: onBackgroundTap,
                        child: list,
                      ),
              ),
            ),
            Positioned(left: 0, right: 0, top: 0, child: header),
          ],
        ),
      ),
    );
  }
}

LiquidGlassCircleButton lunaSettingsSaveButton({
  required Key key,
  required String semanticsLabel,
  required VoidCallback onTap,
}) => LiquidGlassCircleButton(
  key: key,
  size: 46.0,
  rimIntensity: 0.68,
  rimAngleRad: 0.52,
  rimSpread: 0.06,
  motion: LiquidButtonMotion.composeJelly,
  semanticsLabel: semanticsLabel,
  onTap: onTap,
  child: const LunaGlyph.check(size: 20.0, color: LunaColors.pureWhite),
);

/// Renders either the user's custom chat or settings backdrop (solid color or
/// persisted wallpaper image with a gentle dark readability scrim).
class LunaPageBackdrop extends StatelessWidget {
  const LunaPageBackdrop({
    super.key,
    required this.isChat,
    this.adaptiveGlass = false,
    this.preview,
    required this.child,
  });

  final bool isChat;
  final bool adaptiveGlass;
  final AppearanceConfigDto? preview;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final draft = preview;
    if (draft != null) return _buildBackdrop(draft, child);
    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (_, config, body) => _buildBackdrop(config, body!),
      child: child,
    );
  }

  Widget _buildBackdrop(AppearanceConfigDto config, Widget body) {
    final baseColor = Color(
      isChat ? config.chatBgColor : config.settingsBgColor,
    );
    final imagePath = isChat
        ? config.chatBgImagePath
        : config.settingsBgImagePath;
    return LunaWallpaperAvailability(
      path: imagePath,
      builder: (_, existingPath) => _buildBackground(
        body,
        baseColor: baseColor,
        imagePath: existingPath,
      ),
    );
  }

  Widget _buildBackground(
    Widget body, {
    required Color baseColor,
    required String? imagePath,
  }) {
    final hasImage = imagePath != null;
    return AnnotatedRegion<SystemUiOverlayStyle>(
      value: !hasImage && LunaColors.isLight(baseColor)
          ? lunaLightUiOverlayStyle
          : lunaDarkUiOverlayStyle,
      child: LunaBackdropStyle(
        solidColor: hasImage ? null : baseColor,
        adaptiveGlass: isChat || adaptiveGlass,
        child: AnimatedContainer(
          duration: preview == null
              ? const Duration(milliseconds: 320)
              : Duration.zero,
          curve: const Cubic(0.22, 1.0, 0.36, 1.0),
          color: baseColor,
          child: Stack(
            fit: StackFit.expand,
            children: <Widget>[
              AnimatedSwitcher(
                duration: const Duration(milliseconds: 340),
                switchInCurve: const Cubic(0.22, 1.0, 0.36, 1.0),
                switchOutCurve: Curves.easeOutCubic,
                child: hasImage
                    ? Stack(
                        key: ValueKey<String>(imagePath),
                        fit: StackFit.expand,
                        children: <Widget>[
                          LunaCoverFileImage(
                            path: imagePath,
                            errorBuilder: (_, _, _) => const SizedBox.shrink(),
                          ),
                          const IgnorePointer(
                            child: ColoredBox(color: Color(0x88000000)),
                          ),
                        ],
                      )
                    : const SizedBox.shrink(key: ValueKey<String>('no_bg_img')),
              ),
              body,
            ],
          ),
        ),
      ),
    );
  }
}

/// Placement anchor for [showLunaToast].
enum LunaToastAnchor {
  /// Automatically morphs the top [LunaGlassPageHeader] title in-place on
  /// fullscreen sub-pages; falls back to an elevated Liquid Glass pill above
  /// the composer on screens without a page header (e.g. main chat errors).
  auto,

  /// Anchored horizontally inside the left sidebar drawer and elevated cleanly
  /// into the blank canvas above the bottom `聊天` pill & settings gear.
  sidebar,

  /// Forces an elevated floating Liquid Glass pill above bottom controls.
  floating,
}

const double _toastHorizontalPadding = 16.0;
const TextStyle _toastTextStyle = TextStyle(
  inherit: false,
  color: Color(0xFFF1F1F5),
  fontSize: 14.0,
  fontWeight: FontWeight.w600,
  height: 1.18,
  decoration: TextDecoration.none,
);

class _LunaToastSurface extends StatelessWidget {
  const _LunaToastSurface({
    required this.shader,
    required this.emphasized,
    required this.child,
    this.repaint,
    this.ripple = 0.0,
  });

  final ui.FragmentShader? shader;
  final bool emphasized;
  final Widget child;
  final Listenable? repaint;
  final double ripple;

  @override
  Widget build(BuildContext context) {
    return ClipPath(
      clipper: const ShapeBorderClipper(shape: StadiumBorder()),
      child: LiquidGlassBackdrop(
        shader: shader,
        dpr: MediaQuery.devicePixelRatioOf(context),
        repaint: repaint,
        geometryBuilder: (Size size) => LiquidGlassGeometry(
          barRect: (Offset.zero & size).deflate(0.5),
          barRadius: size.height * 0.5,
          press: ripple * 0.10,
          ripple: ripple,
          rimIntensity: 0.59,
          frostStrength: 0.32,
          rimAngleRad: 0.20,
        ),
        child: ColoredBox(
          color: LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light
              ? (emphasized ? const Color(0x33F6D8CE) : const Color(0x26FFFFFF))
              : (emphasized
                    ? const Color(0x881D1716)
                    : const Color(0x88141416)),
          child: child,
        ),
      ),
    );
  }
}

/// Registry connecting [showLunaToast] / [dismissLunaToast] to the active
/// topmost [LunaGlassPageHeader] so sub-page titles morph in-place into a
/// refractive Liquid Glass feedback capsule with zero bottom clutter.
class _LunaHeaderToastRegistry {
  _LunaHeaderToastRegistry._();

  static final List<_LunaGlassPageHeaderState> _stack =
      <_LunaGlassPageHeaderState>[];

  static void register(_LunaGlassPageHeaderState state) {
    _stack.remove(state);
    _stack.add(state);
  }

  static void unregister(_LunaGlassPageHeaderState state) {
    _stack.remove(state);
  }

  static _LunaGlassPageHeaderState? findActiveTarget() {
    for (int i = _stack.length - 1; i >= 0; i--) {
      final _LunaGlassPageHeaderState candidate = _stack[i];
      if (!candidate.mounted) continue;
      final ModalRoute<dynamic>? route = ModalRoute.of(candidate.context);
      if (route == null || route.isCurrent) {
        return candidate;
      }
    }
    return null;
  }

  static void dismissAll() {
    for (final _LunaGlassPageHeaderState state in List.of(_stack)) {
      if (state.mounted) {
        state.dismissToast();
      }
    }
  }
}

/// Shared floating fullscreen page header with circular Liquid Glass back button,
/// centered plump title that **fluidly morphs in-place into a refractive Liquid
/// Glass capsule** when [showLunaToast] fires on this screen, optional right
/// action, and an ultra-subtle status-bar fade (zero horizontal cut line).
class LunaGlassPageHeader extends StatefulWidget {
  const LunaGlassPageHeader({
    super.key,
    required this.title,
    required this.onBack,
    this.backButtonKey,
    this.backRimAngleRad = -0.26,
    this.trailing,
  });

  final String title;
  final VoidCallback onBack;
  final Key? backButtonKey;
  final double backRimAngleRad;
  final Widget? trailing;

  static const Key titleToastCapsuleKey = Key('luna_header_title_toast');

  @override
  State<LunaGlassPageHeader> createState() => _LunaGlassPageHeaderState();
}

class _LunaGlassPageHeaderState extends State<LunaGlassPageHeader>
    with
        TickerProviderStateMixin,
        LiquidGlassShaderState<LunaGlassPageHeader> {
  static const double _capsuleHeight = 40.0;
  static const SpringDescription _expandSpring = SpringDescription(
    mass: 1.0,
    stiffness: 320.0,
    damping: 28.0,
  );
  static const SpringDescription _retractSpring = SpringDescription(
    mass: 1.0,
    stiffness: 295.0,
    damping: 26.0,
  );
  static const Tolerance _morphTol = Tolerance(distance: 0.002, velocity: 0.01);
  static const Tolerance _widthTol = Tolerance(distance: 0.15, velocity: 0.5);

  static const TextStyle _titleStyle = TextStyle(
    color: LunaColors.pureWhite,
    fontSize: 18.0,
    fontWeight: FontWeight.w700,
    letterSpacing: 0.4,
    shadows: <Shadow>[Shadow(color: Color(0xCC000000), blurRadius: 16.0)],
  );

  late final AnimationController _morphController;
  late final AnimationController _widthController;
  late final Listenable _paintListenable;

  Timer? _hideTimer;

  String _toastMessage = '';
  bool _toastIsError = false;
  bool _toastActive = false;
  int _animGen = 0;

  @override
  void initState() {
    super.initState();
    _LunaHeaderToastRegistry.register(this);
    final double titleW = measureLunaTextWidth(widget.title, _titleStyle);
    _morphController = AnimationController.unbounded(vsync: this, value: 0.0);
    _widthController = AnimationController.unbounded(
      vsync: this,
      value: math.max(84.0, titleW + 24.0),
    );
    _paintListenable = Listenable.merge(<Listenable>[
      _morphController,
      _widthController,
    ]);
  }

  @override
  void dispose() {
    _LunaHeaderToastRegistry.unregister(this);
    _hideTimer?.cancel();
    _morphController.dispose();
    _widthController.dispose();
    super.dispose();
  }

  double _maxSafeWidth() {
    final double screenW = MediaQuery.sizeOf(context).width;
    // Leave generous breathing gap from both 46dp side circular buttons.
    return (screenW - 148.0).clamp(156.0, 290.0);
  }

  void showToast(String message, {bool isError = false}) {
    if (!mounted) return;
    final double targetW =
        (measureLunaTextWidth(
                  message,
                  _toastTextStyle,
                  textScaler: MediaQuery.textScalerOf(context),
                ) +
                2 * _toastHorizontalPadding)
            .clamp(76.0, _maxSafeWidth());

    setState(() {
      _toastMessage = message;
      _toastIsError = isError;
      _toastActive = true;
    });

    final int gen = ++_animGen;
    _hideTimer?.cancel();
    _hideTimer = Timer(
      Duration(milliseconds: isError ? 2600 : 2100),
      dismissToast,
    );
    if (MediaQuery.disableAnimationsOf(context)) {
      _morphController.value = 1.0;
      _widthController.value = targetW;
      return;
    }

    _morphController
        .animateWith(
          SpringSimulation(
            _expandSpring,
            _morphController.value.clamp(0.0, 1.05),
            1.0,
            _morphController.velocity.clamp(-3.0, 4.0),
            tolerance: _morphTol,
          ),
        )
        .whenComplete(() {
          if (mounted &&
              gen == _animGen &&
              _toastActive &&
              !_morphController.isAnimating) {
            _morphController.value = 1.0;
          }
        });

    _widthController.animateWith(
      SpringSimulation(
        _expandSpring,
        _widthController.value,
        targetW,
        _widthController.velocity.clamp(-400.0, 400.0),
        tolerance: _widthTol,
      ),
    );
  }

  void dismissToast() {
    _hideTimer?.cancel();
    _hideTimer = null;
    if (!mounted || (!_toastActive && _morphController.value <= 0.002)) {
      return;
    }
    final double titleW = (measureLunaTextWidth(widget.title, _titleStyle) + 24.0)
        .clamp(76.0, 180.0);
    setState(() => _toastActive = false);
    final int gen = ++_animGen;
    if (MediaQuery.disableAnimationsOf(context)) {
      _morphController.value = 0.0;
      _widthController.value = titleW;
      _toastMessage = '';
      return;
    }

    _morphController
        .animateWith(
          SpringSimulation(
            _retractSpring,
            _morphController.value.clamp(0.0, 1.05),
            0.0,
            _morphController.velocity.clamp(-4.0, 2.0),
            tolerance: _morphTol,
          ),
        )
        .whenComplete(() {
          if (mounted &&
              gen == _animGen &&
              !_toastActive &&
              !_morphController.isAnimating) {
            _morphController.value = 0.0;
            setState(() => _toastMessage = '');
          }
        });

    _widthController.animateWith(
      SpringSimulation(
        _retractSpring,
        _widthController.value,
        titleW,
        _widthController.velocity.clamp(-400.0, 400.0),
        tolerance: _widthTol,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final double topInset = MediaQuery.paddingOf(context).top;
    const double rim = 0.68;

    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (BuildContext context, AppearanceConfigDto cfg, _) {
        final pageForeground = LunaBackdropStyle.pageForegroundOf(context);
        final glassForeground = LunaBackdropStyle.glassForegroundOf(context);
        final titleStyle = LunaColors.isLight(pageForeground)
            ? _titleStyle
            : _titleStyle.copyWith(color: pageForeground, shadows: const []);
        final Color veilBase =
            LunaBackdropStyle.solidColorOf(context) ??
            (cfg.settingsBgImagePath.isEmpty &&
                    !LunaColors.isLight(Color(cfg.settingsBgColor))
                ? Color(cfg.settingsBgColor)
                : LunaColors.pureBlack);

        return Stack(
          clipBehavior: Clip.none,
          children: <Widget>[
            // Keep top status-bar icons clean with an ultra-subtle fade strictly
            // confined to the status-bar zone (never crossing below the buttons
            // so scrolling cards/pills NEVER get sliced by a dark horizontal line).
            Positioned(
              left: 0.0,
              right: 0.0,
              top: 0.0,
              height: topInset + 18.0,
              child: IgnorePointer(
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    gradient: LinearGradient(
                      begin: Alignment.topCenter,
                      end: Alignment.bottomCenter,
                      colors: <Color>[
                        veilBase.withValues(alpha: 0.88),
                        veilBase.withValues(alpha: 0.62),
                        veilBase.withValues(alpha: 0.28),
                        veilBase.withValues(alpha: 0.08),
                        veilBase.withValues(alpha: 0.0),
                      ],
                      stops: const <double>[0.0, 0.36, 0.64, 0.86, 1.0],
                    ),
                  ),
                ),
              ),
            ),
            Padding(
              padding: EdgeInsets.fromLTRB(16.0, topInset + 10.0, 16.0, 12.0),
              child: SizedBox(
                height: 46.0,
                child: Stack(
                  alignment: Alignment.center,
                  children: <Widget>[
                    Align(
                      alignment: Alignment.centerLeft,
                      child: LiquidGlassCircleButton(
                        key: widget.backButtonKey,
                        size: 46.0,
                        rimIntensity: rim,
                        rimAngleRad: widget.backRimAngleRad,
                        rimSpread: 0.08,
                        motion: LiquidButtonMotion.dropletSquish,
                        semanticsLabel: '返回',
                        onTap: widget.onBack,
                        child: LunaGlyph.backArrow(
                          size: 20.0,
                          color: glassForeground,
                        ),
                      ),
                    ),
                    // Center title that fluidly liquid-morphs in-place into a
                    // refractive Liquid Glass feedback capsule when triggered.
                    AnimatedBuilder(
                      animation: _paintListenable,
                      builder: (BuildContext context, _) {
                        final double rawMorph = _morphController.value;
                        final double morph = rawMorph.clamp(0.0, 1.0);
                        if (morph <= 0.004 && !_toastActive) {
                          return Text(widget.title, style: titleStyle);
                        }

                        final double maxW = _maxSafeWidth();
                        final double capsuleW = _widthController.value.clamp(
                          76.0,
                          maxW + 12.0,
                        );
                        final double speedNorm =
                            (_widthController.velocity.abs() / 360.0).clamp(
                              0.0,
                              1.0,
                            );
                        final double ripple = speedNorm * 0.24;

                        final double titleOpacity =
                            1.0 - (morph / 0.48).clamp(0.0, 1.0);
                        final double capsuleOpacity = (morph / 0.58).clamp(
                          0.0,
                          1.0,
                        );
                        final double toastTextOpacity = ((morph - 0.32) / 0.53)
                            .clamp(0.0, 1.0);

                        return Stack(
                          alignment: Alignment.center,
                          children: <Widget>[
                            if (titleOpacity > 0.01)
                              IgnorePointer(
                                child: Opacity(
                                  opacity: titleOpacity,
                                  child: Text(widget.title, style: titleStyle),
                                ),
                              ),
                            if (capsuleOpacity > 0.01)
                              GestureDetector(
                                behavior: HitTestBehavior.opaque,
                                onTap: dismissToast,
                                child: Opacity(
                                  opacity: capsuleOpacity,
                                  child: SizedBox(
                                    key: LunaGlassPageHeader
                                        .titleToastCapsuleKey,
                                    width: capsuleW,
                                    height: _capsuleHeight,
                                    child: _LunaToastSurface(
                                      shader: glassShader,
                                      repaint: _paintListenable,
                                      emphasized: _toastIsError,
                                      ripple: ripple,
                                      child: Semantics(
                                        liveRegion: true,
                                        label: _toastMessage,
                                        excludeSemantics: true,
                                        child: Padding(
                                          padding: const EdgeInsets.symmetric(
                                            horizontal: _toastHorizontalPadding,
                                          ),
                                          child: Center(
                                            child: Opacity(
                                              opacity: toastTextOpacity,
                                              child: Text(
                                                _toastMessage,
                                                maxLines: 2,
                                                overflow: TextOverflow.ellipsis,
                                                textAlign: TextAlign.center,
                                                style: _toastTextStyle.copyWith(
                                                  color: glassForeground,
                                                ),
                                              ),
                                            ),
                                          ),
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                          ],
                        );
                      },
                    ),
                    if (widget.trailing != null)
                      Align(
                        alignment: Alignment.centerRight,
                        child: widget.trailing!,
                      ),
                  ],
                ),
              ),
            ),
          ],
        );
      },
    );
  }
}

/// Spring-physics gliding liquid-capsule segmented selector.
///
/// The active indicator glides smoothly across segments using a real
/// [SpringSimulation] and subtly stretches along its motion axis mid-glide
/// like liquid mercury before settling cleanly over the target label.
class LunaSlidingLiquidSegment extends StatefulWidget {
  const LunaSlidingLiquidSegment({
    super.key,
    required this.labels,
    required this.selectedIndex,
    required this.accent,
    required this.onSelected,
    this.height = 34.0,
    this.fontSize = 12.5,
  });

  final List<String> labels;
  final int selectedIndex;
  final Color accent;
  final ValueChanged<int> onSelected;
  final double height;
  final double fontSize;

  @override
  State<LunaSlidingLiquidSegment> createState() =>
      _LunaSlidingLiquidSegmentState();
}

class _LunaSlidingLiquidSegmentState extends State<LunaSlidingLiquidSegment>
    with SingleTickerProviderStateMixin {
  static const SpringDescription _glideSpring = SpringDescription(
    mass: 1.0,
    stiffness: 380.0,
    damping: 27.5,
  );
  static const Tolerance _tol = Tolerance(distance: 0.002, velocity: 0.01);

  late final AnimationController _posController;

  @override
  void initState() {
    super.initState();
    _posController = AnimationController.unbounded(
      vsync: this,
      value: widget.selectedIndex.toDouble(),
    );
  }

  @override
  void didUpdateWidget(covariant LunaSlidingLiquidSegment oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.selectedIndex != widget.selectedIndex) {
      final double target = widget.selectedIndex.toDouble();
      if (widget.selectedIndex < 0) {
        _posController.stop();
      } else {
        final double start = _posController.value.clamp(
          0.0,
          math.max(0.0, (widget.labels.length - 1).toDouble()),
        );
        _posController.animateWith(
          SpringSimulation(
            _glideSpring,
            start,
            target,
            _posController.velocity.clamp(-6.0, 6.0),
            tolerance: _tol,
          ),
        );
      }
    }
  }

  @override
  void dispose() {
    _posController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final int count = widget.labels.length;
    if (count == 0) return const SizedBox.shrink();
    final double radius = widget.height * 0.5;
    final bool hasSelection =
        widget.selectedIndex >= 0 && widget.selectedIndex < count;

    return Container(
      height: widget.height,
      padding: const EdgeInsets.all(2.5),
      decoration: BoxDecoration(
        color: const Color(0x10FFFFFF),
        borderRadius: BorderRadius.circular(radius),
      ),
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints constraints) {
          final double totalW = constraints.maxWidth;
          final double segW = totalW / count;
          final double innerH = widget.height - 5.0;
          final double innerR = innerH * 0.5;

          return Stack(
            children: <Widget>[
              if (hasSelection)
                AnimatedBuilder(
                  animation: _posController,
                  builder: (BuildContext context, _) {
                    final double pos = _posController.value.clamp(
                      0.0,
                      (count - 1).toDouble(),
                    );
                    final double speed = _posController.velocity.abs();
                    // Subtle liquid droplet elongation during rapid glide.
                    final double stretch = (speed * 0.018).clamp(0.0, 0.14);
                    final double pillW = (segW * (1.0 + stretch)).clamp(
                      segW,
                      totalW,
                    );
                    final double center = (pos + 0.5) * segW;
                    final double left = (center - pillW * 0.5).clamp(
                      0.0,
                      math.max(0.0, totalW - pillW),
                    );
                    return Positioned(
                      left: left,
                      top: 0.0,
                      width: pillW,
                      height: innerH,
                      child: DecoratedBox(
                        decoration: BoxDecoration(
                          color: widget.accent.withAlpha(0x3D),
                          borderRadius: BorderRadius.circular(innerR),
                          border: Border.all(
                            color: widget.accent.withAlpha(0x55),
                            width: 0.65,
                          ),
                        ),
                      ),
                    );
                  },
                ),
              Row(
                children: List<Widget>.generate(count, (int i) {
                  final bool selected = i == widget.selectedIndex;
                  return Expanded(
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onTap: () => widget.onSelected(i),
                      child: Center(
                        child: AnimatedDefaultTextStyle(
                          duration: const Duration(milliseconds: 180),
                          curve: Curves.easeOutCubic,
                          style: TextStyle(
                            color: selected
                                ? LunaColors.pureWhite
                                : const Color(0x8CFFFFFF),
                            fontSize: widget.fontSize,
                            fontWeight: selected
                                ? FontWeight.w700
                                : FontWeight.w500,
                          ),
                          child: Text(
                            widget.labels[i],
                            maxLines: 1,
                            overflow: TextOverflow.clip,
                          ),
                        ),
                      ),
                    ),
                  );
                }),
              ),
            ],
          );
        },
      ),
    );
  }
}

/// Delicate symmetrically centered horizontal hairline divider inside grouped
/// Liquid Glass cards (strictly equal left/right margins — never offset right).
class LunaGlassCardDivider extends StatelessWidget {
  const LunaGlassCardDivider({super.key, this.indent = 18.0});

  /// Kept optional for call-site compatibility; dividers always stay centered.
  final double indent;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 18.0),
      child: Divider(
        height: 1.0,
        thickness: 0.7,
        color: LunaBackdropStyle.glassForegroundOf(context).withAlpha(0x16),
      ),
    );
  }
}

/// Shared fluid `sminCubic` liquid-droplet global character card selector (`当前人设`),
/// used identically in `设置` (below the Persona island) and inside `人设`.
class LunaCurrentPersonaDropletBar extends StatefulWidget {
  const LunaCurrentPersonaDropletBar({
    super.key,
    this.barKey,
    this.rimAngleRad = 0.32,
    this.onCardSelected,
    this.onCreateNewCard,
  });

  final Key? barKey;
  final double rimAngleRad;
  final ValueChanged<CharacterCardDto>? onCardSelected;
  final VoidCallback? onCreateNewCard;

  static const Key defaultBarKey = Key('luna_current_persona_selector');
  static const Key dropletListKey = Key('luna_current_persona_droplet');

  @override
  State<LunaCurrentPersonaDropletBar> createState() =>
      _LunaCurrentPersonaDropletBarState();
}

class _LunaCurrentPersonaDropletBarState
    extends State<LunaCurrentPersonaDropletBar>
    with
        SingleTickerProviderStateMixin,
        LiquidGlassShaderState<LunaCurrentPersonaDropletBar> {
  static const double _barHeight = 56.0;
  static const double _dropletGap = 10.0;
  static const double _rowHeight = 46.0;
  static const double _maxListHeight = 236.0;

  // Silky viscoelastic droplet release & critically-damped fluid retraction
  // (zero harsh slam, zero jank against sibling cards).
  static const SpringDescription _openSpring = SpringDescription(
    mass: 1.0,
    stiffness: 300.0,
    damping: 23.0,
  );
  static const SpringDescription _closeSpring = SpringDescription(
    mass: 1.0,
    stiffness: 330.0,
    damping: 31.5,
  );
  static const Tolerance _tol = Tolerance(distance: 0.003, velocity: 0.015);

  late final AnimationController _dropletController;
  bool _isOpen = false;
  bool _fastMotionEntered = false;
  int _animGen = 0;
  CharacterCardDto? _optimisticCard;

  @override
  void initState() {
    super.initState();
    _dropletController = AnimationController.unbounded(vsync: this, value: 0.0)
      ..addListener(LiquidGlassFastMotion.notifyLayoutShift);
  }

  void _enterFastMotion() {
    if (!_fastMotionEntered) {
      _fastMotionEntered = true;
      LiquidGlassFastMotion.enter();
    }
  }

  void _exitFastMotion() {
    if (_fastMotionEntered) {
      _fastMotionEntered = false;
      LiquidGlassFastMotion.exit();
    }
  }

  @override
  void dispose() {
    _exitFastMotion();
    _dropletController
      ..removeListener(LiquidGlassFastMotion.notifyLayoutShift)
      ..dispose();
    super.dispose();
  }

  Future<void> _animateTo(bool open, {double? initialVelocity}) {
    final int gen = ++_animGen;
    final double start = _dropletController.value.clamp(0.0, 1.06);
    final double target = open ? 1.0 : 0.0;
    final double velocity = initialVelocity ?? (open ? 2.1 : -1.35);
    _enterFastMotion();
    if (_isOpen != open) {
      setState(() => _isOpen = open);
    }
    return _dropletController
        .animateWith(
          SpringSimulation(
            open ? _openSpring : _closeSpring,
            start,
            target,
            velocity,
            tolerance: _tol,
          ),
        )
        .whenComplete(() {
          if (mounted && gen == _animGen) {
            if (!_dropletController.isAnimating) {
              _dropletController.value = target;
            }
            _exitFastMotion();
          }
        });
  }

  void _toggle() {
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    unawaited(_animateTo(!_isOpen));
  }

  Future<void> _pickCard(CharacterCardDto card) async {
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();

    final String currentActiveId = LunaRustBridge.activeCharacterCard.id;
    final bool changed = card.id != currentActiveId;

    // 1. Optimistically update the pill title immediately and start the smooth
    //    fluid retraction FIRST — zero blocking FFI/disk/form rebuilds while
    //    the droplet glides back into the main capsule.
    if (changed && mounted) {
      setState(() => _optimisticCard = card);
    }
    await _animateTo(false, initialVelocity: -1.15);

    if (!mounted) return;
    if (changed) {
      await LunaRustBridge.selectCharacterCard(card.id);
      if (!mounted) return;
      _optimisticCard = null;
      widget.onCardSelected?.call(LunaRustBridge.activeCharacterCard);
    } else {
      _optimisticCard = null;
      widget.onCardSelected?.call(LunaRustBridge.activeCharacterCard);
    }
  }

  Future<void> _handleCreateNew() async {
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    if (_isOpen) {
      await _animateTo(false, initialVelocity: -1.25);
    }
    if (!mounted) return;
    widget.onCreateNewCard?.call();
  }

  double _targetDropletHeight(int itemCount) {
    final int rows = itemCount + (widget.onCreateNewCard != null ? 1 : 0);
    return (rows * _rowHeight + 12.0).clamp(56.0, _maxListHeight);
  }

  @override
  Widget build(BuildContext context) {
    final double dpr = MediaQuery.devicePixelRatioOf(context);
    return ValueListenableBuilder<PersonaLibraryDto>(
      valueListenable: LunaRustBridge.personaLibrary,
      builder: (BuildContext context, PersonaLibraryDto library, _) {
        final CharacterCardDto realActive = LunaRustBridge.activeCharacterCard;
        final CharacterCardDto active = _optimisticCard ?? realActive;
        final double targetH = _targetDropletHeight(library.cards.length);

        final foreground = LunaBackdropStyle.glassForegroundOf(context);
        // Pre-build static bar & list subtrees OUTSIDE AnimatedBuilder so
        // every frame of the 120Hz droplet spring does 0 widget rebuilds.
        final Widget barHeader = Positioned(
          left: 0.0,
          right: 0.0,
          top: 0.0,
          height: _barHeight,
          child: RepaintBoundary(
            child: ClipRRect(
              borderRadius: BorderRadius.circular(26.0),
              child: Material(
                color: Colors.transparent,
                child: InkWell(
                  key:
                      widget.barKey ??
                      LunaCurrentPersonaDropletBar.defaultBarKey,
                  onTap: _toggle,
                  splashColor: foreground.withAlpha(0x14),
                  highlightColor: foreground.withAlpha(0x0B),
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 18.0),
                    child: Row(
                      children: <Widget>[
                        SizedBox(
                          width: 22.0,
                          child: Center(
                            child: LunaGlyph.sparkleStar(
                              size: 19.5,
                              color: foreground,
                              filled: true,
                            ),
                          ),
                        ),
                        const SizedBox(width: 14.0),
                        Text(
                          '当前人设',
                          style: TextStyle(
                            color: foreground,
                            fontSize: 15.5,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                        const SizedBox(width: 12.0),
                        Expanded(
                          child: AnimatedSwitcher(
                            duration: const Duration(milliseconds: 220),
                            switchInCurve: const Cubic(0.20, 0.96, 0.30, 1.0),
                            switchOutCurve: Curves.easeOutCubic,
                            transitionBuilder:
                                (Widget child, Animation<double> anim) {
                                  return FadeTransition(
                                    opacity: anim,
                                    child: SlideTransition(
                                      position: Tween<Offset>(
                                        begin: const Offset(0.0, 0.22),
                                        end: Offset.zero,
                                      ).animate(anim),
                                      child: child,
                                    ),
                                  );
                                },
                            child: Align(
                              key: ValueKey<String>(
                                '${active.id}_${active.name}',
                              ),
                              alignment: Alignment.centerRight,
                              child: Text(
                                active.name,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                textAlign: TextAlign.end,
                                style: TextStyle(
                                  color: foreground,
                                  fontSize: 14.0,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 6.0),
                        AnimatedRotation(
                          turns: _isOpen ? 0.25 : 0.0,
                          duration: const Duration(milliseconds: 240),
                          curve: const Cubic(0.22, 1.0, 0.36, 1.0),
                          child: LunaGlyph.chevronRight(
                            size: 15.5,
                            color: foreground.withAlpha(0xAA),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        );

        final List<Widget> listRows = <Widget>[];
        for (int i = 0; i < library.cards.length; i++) {
          final CharacterCardDto card = library.cards[i];
          final bool selected = card.id == active.id;
          if (i > 0) {
            listRows.add(const LunaGlassCardDivider());
          }
          listRows.add(
            Material(
              color: Colors.transparent,
              child: InkWell(
                onTap: () => _pickCard(card),
                splashColor: foreground.withAlpha(0x16),
                highlightColor: foreground.withAlpha(0x0C),
                child: SizedBox(
                  height: _rowHeight,
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 18.0),
                    child: Row(
                      children: <Widget>[
                        LunaGlyph.sparkleStar(
                          size: 15.0,
                          color: selected
                              ? foreground
                              : foreground.withAlpha(0x75),
                          filled: selected,
                        ),
                        const SizedBox(width: 11.0),
                        Expanded(
                          child: Text(
                            card.name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              color: foreground,
                              fontSize: 14.2,
                              fontWeight: selected
                                  ? FontWeight.w700
                                  : FontWeight.w400,
                            ),
                          ),
                        ),
                        if (selected)
                          LunaGlyph.check(size: 16.0, color: foreground),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          );
        }
        if (widget.onCreateNewCard != null) {
          if (listRows.isNotEmpty) {
            listRows.add(const LunaGlassCardDivider());
          }
          listRows.add(
            Material(
              color: Colors.transparent,
              child: InkWell(
                onTap: _handleCreateNew,
                splashColor: foreground.withAlpha(0x16),
                highlightColor: foreground.withAlpha(0x0C),
                child: SizedBox(
                  height: _rowHeight,
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 18.0),
                    child: Row(
                      children: <Widget>[
                        LunaGlyph.plus(size: 15.0, color: foreground),
                        const SizedBox(width: 11.0),
                        Text(
                          '新建角色卡',
                          style: TextStyle(
                            color: foreground,
                            fontSize: 14.0,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          );
        }

        final Widget cachedDropletList = RepaintBoundary(
          child: ClipRRect(
            key: LunaCurrentPersonaDropletBar.dropletListKey,
            borderRadius: BorderRadius.circular(24.0),
            child: SingleChildScrollView(
              padding: const EdgeInsets.symmetric(vertical: 6.0),
              physics: const BouncingScrollPhysics(),
              child: Column(mainAxisSize: MainAxisSize.min, children: listRows),
            ),
          ),
        );

        return AnimatedBuilder(
          animation: _dropletController,
          child: cachedDropletList,
          builder: (BuildContext context, Widget? listChild) {
            final double rawT = _dropletController.value;
            final double t = rawT.clamp(0.0, 1.08);
            final double clampedT = rawT.clamp(0.0, 1.0);
            final double extraH =
                (targetH + _dropletGap) * rawT.clamp(0.0, 1.04);
            final double totalH = _barHeight + extraH;
            // Fade rows cleanly out early during retraction so the
            // shrinking liquid droplet merges back pure & crisp.
            final double contentOpacity = ((clampedT - 0.34) / 0.46).clamp(
              0.0,
              1.0,
            );
            final double contentScale = (0.92 + 0.08 * clampedT).clamp(
              0.90,
              1.02,
            );

            LiquidGlassGeometry resolveGeometry(Size boxSize) {
              final double fullW = math.max(2.0, boxSize.width - 1.0);
              final Rect barRect = Rect.fromLTWH(
                0.5,
                0.5,
                fullW,
                _barHeight - 1.0,
              );
              if (clampedT <= 0.005) {
                return LiquidGlassGeometry(
                  barRect: barRect,
                  barRadius: 26.0,
                  rimIntensity: 0.60,
                  frostStrength: 0.39,
                  rimAngleRad: widget.rimAngleRad,
                  rimSpread: 0.04,
                );
              }
              final double startW = math.min(156.0, fullW * 0.50);
              const double startH = 34.0;
              final double dropW = ui.lerpDouble(startW, fullW, clampedT)!;
              final double dropH = ui.lerpDouble(startH, targetH, clampedT)!;
              final double centerX = ui.lerpDouble(
                fullW * 0.55,
                0.5 + fullW * 0.5,
                clampedT,
              )!;
              final double centerY = ui.lerpDouble(
                _barHeight - startH * 0.44,
                _barHeight + _dropletGap + targetH * 0.5,
                t,
              )!;
              final double bridgeEnv = math.sin(clampedT * math.pi);
              final double sminK = (bridgeEnv * 24.0 * (1.0 - 0.16 * clampedT))
                  .clamp(0.0, 24.0);
              return LiquidGlassGeometry(
                barRect: barRect,
                barRadius: 26.0,
                menuRect: Rect.fromCenter(
                  center: Offset(centerX, centerY),
                  width: dropW.clamp(24.0, fullW),
                  height: dropH.clamp(24.0, targetH + 6.0),
                ),
                menuRadius: math.min(24.0, dropH * 0.5),
                menuVisibility: (clampedT / 0.24).clamp(0.0, 1.0),
                sminK: sminK,
                timeRadians: clampedT * math.pi * 0.75,
                rimIntensity: 0.62,
                frostStrength: 0.39,
                rimAngleRad: widget.rimAngleRad,
                rimSpread: 0.04,
              );
            }

            return SizedBox(
              height: totalH,
              child: LiquidGlassBackdrop(
                shader: glassShader,
                dpr: dpr,
                geometryBuilder: resolveGeometry,
                repaint: _dropletController,
                child: Stack(
                  clipBehavior: Clip.none,
                  children: <Widget>[
                    barHeader,
                    if (contentOpacity > 0.01)
                      Positioned(
                        left: 0.0,
                        right: 0.0,
                        top: _barHeight + _dropletGap,
                        height: targetH,
                        child: IgnorePointer(
                          ignoring: !_isOpen,
                          child: Opacity(
                            opacity: contentOpacity,
                            child: Transform.scale(
                              scale: contentScale,
                              alignment: Alignment.topCenter,
                              child: listChild,
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            );
          },
        );
      },
    );
  }
}

/// Context-aware Liquid Glass feedback manager:
/// - On fullscreen sub-pages with [LunaGlassPageHeader], routes to the header's
///   in-place title-to-Liquid-Glass capsule morph (zero bottom button overlap).
/// - On sidebar disappearance actions (`anchor: LunaToastAnchor.sidebar`),
///   elevates a true refractive Liquid Glass pill centered strictly inside the
///   sidebar's open blank area above `聊天` + settings gear.
/// - On chat canvas errors, floats cleanly above the bottom input bar.
class _LunaToastManager {
  _LunaToastManager._();

  static OverlayEntry? _entry;
  static GlobalKey<_LunaLiquidToastBannerState>? _bannerKey;

  static const Key sidebarToastKey = Key('luna_sidebar_floating_toast');

  static void show(
    BuildContext context,
    String message, {
    bool isError = false,
    bool isDestructive = false,
    LunaToastAnchor anchor = LunaToastAnchor.auto,
  }) {
    if (anchor == LunaToastAnchor.auto) {
      final _LunaGlassPageHeaderState? header =
          _LunaHeaderToastRegistry.findActiveTarget();
      if (header != null) {
        _disposeEntry();
        header.showToast(message, isError: isError || isDestructive);
        return;
      }
    }

    final OverlayState? overlay = Overlay.maybeOf(context, rootOverlay: true);
    if (overlay == null) return;

    final _LunaLiquidToastBannerState? active = _bannerKey?.currentState;
    if (_entry != null &&
        active != null &&
        active.mounted &&
        active.widget.anchor == anchor) {
      active.update(
        message: message,
        isError: isError,
        isDestructive: isDestructive,
      );
      return;
    }

    _disposeEntry();
    final GlobalKey<_LunaLiquidToastBannerState> key =
        GlobalKey<_LunaLiquidToastBannerState>();
    _bannerKey = key;
    late final OverlayEntry entry;
    entry = OverlayEntry(
      builder: (BuildContext ctx) => _LunaLiquidToastBanner(
        key: key,
        initialMessage: message,
        initialIsError: isError,
        initialIsDestructive: isDestructive,
        anchor: anchor,
        onDismissed: () {
          if (_entry == entry) {
            _disposeEntry();
          }
        },
      ),
    );
    _entry = entry;
    overlay.insert(entry);
  }

  static void dismiss() {
    _LunaHeaderToastRegistry.dismissAll();
    final _LunaLiquidToastBannerState? active = _bannerKey?.currentState;
    if (active != null && active.mounted) {
      active.dismissNow();
    } else {
      _disposeEntry();
    }
  }

  static void _disposeEntry() {
    _entry?.remove();
    _entry = null;
    _bannerKey = null;
  }
}

class _LunaLiquidToastBanner extends StatefulWidget {
  const _LunaLiquidToastBanner({
    super.key,
    required this.initialMessage,
    required this.initialIsError,
    required this.initialIsDestructive,
    required this.anchor,
    required this.onDismissed,
  });

  final String initialMessage;
  final bool initialIsError;
  final bool initialIsDestructive;
  final LunaToastAnchor anchor;
  final VoidCallback onDismissed;

  @override
  State<_LunaLiquidToastBanner> createState() => _LunaLiquidToastBannerState();
}

class _LunaLiquidToastBannerState extends State<_LunaLiquidToastBanner>
    with
        SingleTickerProviderStateMixin,
        LiquidGlassShaderState<_LunaLiquidToastBanner> {
  static const _easeOut = Cubic(0.23, 1.0, 0.32, 1.0);

  late final AnimationController _progress;
  Timer? _hideTimer;
  late String _message;
  late bool _emphasized;
  bool _isDismissing = false;

  @override
  void initState() {
    super.initState();
    _message = widget.initialMessage;
    _emphasized = widget.initialIsError || widget.initialIsDestructive;
    _progress = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 205),
      reverseDuration: const Duration(milliseconds: 150),
    );
    _progress.animateTo(1.0, curve: _easeOut);
    _scheduleHide();
  }

  void update({
    required String message,
    required bool isError,
    required bool isDestructive,
  }) {
    setState(() {
      _message = message;
      _emphasized = isError || isDestructive;
      _isDismissing = false;
    });
    if (_progress.value < 1.0) _progress.animateTo(1.0, curve: _easeOut);
    _scheduleHide();
  }

  void _scheduleHide() {
    _hideTimer?.cancel();
    _hideTimer = Timer(
      Duration(milliseconds: _emphasized ? 2600 : 2100),
      dismissNow,
    );
  }

  void dismissNow() {
    if (_isDismissing || !mounted) return;
    setState(() => _isDismissing = true);
    _hideTimer?.cancel();
    _progress.animateBack(0.0, curve: Curves.easeOutCubic).whenComplete(() {
      if (mounted && _isDismissing) widget.onDismissed();
    });
  }

  @override
  void dispose() {
    _hideTimer?.cancel();
    _progress.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final double screenWidth = MediaQuery.sizeOf(context).width;
    final double safeBottom = MediaQuery.paddingOf(context).bottom;
    final double keyboard = MediaQuery.viewInsetsOf(context).bottom;
    final bool reduceMotion = MediaQuery.disableAnimationsOf(context);
    final bool isSidebar = widget.anchor == LunaToastAnchor.sidebar;
    final double drawerWidth = math.min(screenWidth * 0.785, 340.0);
    final double bottom = isSidebar
        ? safeBottom + 98.0
        : math.max(keyboard, safeBottom) + 86.0;

    return Positioned(
      left: isSidebar ? 16.0 : 24.0,
      right: isSidebar ? null : 24.0,
      width: isSidebar ? math.max(120.0, drawerWidth - 32.0) : null,
      bottom: bottom,
      child: IgnorePointer(
        ignoring: _isDismissing,
        child: Center(
          child: AnimatedBuilder(
            animation: _progress,
            builder: (context, child) {
              final remaining = 1.0 - _progress.value;
              return Opacity(
                opacity: _progress.value,
                child: Transform.translate(
                  offset: Offset(0.0, reduceMotion ? 0.0 : 8.0 * remaining),
                  child: Transform.scale(
                    scale: reduceMotion ? 1.0 : 1.0 - 0.04 * remaining,
                    child: child,
                  ),
                ),
              );
            },
            child: GestureDetector(
              key: isSidebar ? _LunaToastManager.sidebarToastKey : null,
              onTap: dismissNow,
              onVerticalDragEnd: (details) {
                if ((details.primaryVelocity ?? 0.0) > 120.0) dismissNow();
              },
              child: _LunaToastSurface(
                shader: glassShader,
                emphasized: _emphasized,
                repaint: _progress,
                child: AnimatedSize(
                  alignment: Alignment.center,
                  duration: reduceMotion
                      ? Duration.zero
                      : const Duration(milliseconds: 170),
                  curve: _easeOut,
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(minHeight: 40.0),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: _toastHorizontalPadding,
                        vertical: 10.0,
                      ),
                      child: Center(
                        widthFactor: 1,
                        heightFactor: 1,
                        child: Semantics(
                          liveRegion: true,
                          label: _message,
                          excludeSemantics: true,
                          child: AnimatedSwitcher(
                            duration: const Duration(milliseconds: 140),
                            switchInCurve: Curves.easeOutCubic,
                            child: Text(
                              _message,
                              key: ValueKey(_message),
                              maxLines: 2,
                              overflow: TextOverflow.ellipsis,
                              textAlign: TextAlign.center,
                              style: _toastTextStyle,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Shows context-aware Liquid Glass feedback:
/// - Fullscreen sub-pages: morphs the centered header title in-place into a
///   refractive Liquid Glass capsule.
/// - Sidebar disappearance actions (`anchor: LunaToastAnchor.sidebar`): floats
///   inside the sidebar's blank canvas well above `聊天` + settings gear.
void showLunaToast(
  BuildContext context,
  String message, {
  bool isError = false,
  bool isDestructive = false,
  LunaToastAnchor anchor = LunaToastAnchor.auto,
}) {
  final label = message.trim();
  if (label.isEmpty) return;
  HapticFeedback.selectionClick();
  _LunaToastManager.show(
    context,
    label,
    isError: isError,
    isDestructive: isDestructive,
    anchor: anchor,
  );
}

/// Dismisses any active header title capsule or floating liquid toast smoothly.
void dismissLunaToast() => _LunaToastManager.dismiss();
