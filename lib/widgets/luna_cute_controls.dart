import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_monet.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_prism_localizations.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_measurement.dart';
import 'package:luna/widgets/luna_wallpaper_availability.dart';

class LunaSettingsPage extends StatelessWidget {
  const LunaSettingsPage({
    super.key,
    required this.screenKey,
    required this.controller,
    required this.header,
    this.children = const [],
    this.buildChildren,
    this.repaint,
    this.isFastTransition,
    this.onBackgroundTap,
    this.bottomPadding = 32,
    this.adaptiveGlass = false,
  }) : slivers = null,
       buildSlivers = null;

  const LunaSettingsPage.slivers({
    super.key,
    required this.screenKey,
    required this.controller,
    required this.header,
    this.slivers = const [],
    this.buildSlivers,
    this.repaint,
    this.isFastTransition,
    this.bottomPadding = 32,
    this.adaptiveGlass = false,
  }) : children = null,
       buildChildren = null,
       onBackgroundTap = null;

  final Key screenKey;
  final ScrollController controller;
  final LunaGlassPageHeader header;
  final List<Widget>? children;
  final List<Widget> Function(BuildContext)? buildChildren;
  final List<Widget>? slivers;
  final List<Widget> Function(BuildContext)? buildSlivers;
  final Listenable? repaint;
  final bool Function()? isFastTransition;
  final VoidCallback? onBackgroundTap;
  final double bottomPadding;
  final bool adaptiveGlass;

  @override
  Widget build(BuildContext context) {
    final safe = MediaQuery.paddingOf(context);
    final padding = EdgeInsets.fromLTRB(
      16 + safe.left,
      safe.top + 82,
      16 + safe.right,
      safe.bottom + bottomPadding,
    );
    return Scaffold(
      key: screenKey,
      backgroundColor: Colors.transparent,
      body: LunaPageBackdrop(
        isChat: false,
        adaptiveGlass: adaptiveGlass,
        child: Stack(
          children: [
            Positioned.fill(
              child: LiquidGlassTransformScope(
                repaint: repaint ?? controller,
                isFastTransition: isFastTransition,
                child: Builder(
                  builder: (context) {
                    final rows = buildChildren?.call(context) ?? children;
                    final list = CustomScrollView(
                      controller: controller,
                      physics: const BouncingScrollPhysics(
                        parent: AlwaysScrollableScrollPhysics(),
                      ),
                      slivers: [
                        SliverPadding(
                          padding: padding,
                          sliver: rows != null
                              ? SliverList.list(children: rows)
                              : SliverMainAxisGroup(
                                  slivers:
                                      buildSlivers?.call(context) ?? slivers!,
                                ),
                        ),
                      ],
                    );
                    return onBackgroundTap == null
                        ? list
                        : GestureDetector(
                            behavior: HitTestBehavior.translucent,
                            onTap: onBackgroundTap,
                            child: list,
                          );
                  },
                ),
              ),
            ),
            Positioned(
              left: safe.left,
              right: safe.right,
              top: 0,
              child: header,
            ),
          ],
        ),
      ),
    );
  }
}

Color lunaSettingsErrorColor(BuildContext context) {
  if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
      LunaThemeScope.maybeOf(context) != null) {
    return prism.Theme.of(context).colorScheme.error;
  }
  return LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light
      ? const Color(0xFF9F2735)
      : const Color(0xFFFFA0AA);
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
  child: Builder(
    builder: (context) => LunaGlyph.check(
      size: 20,
      color: LunaBackdropStyle.glassForegroundOf(context),
    ),
  ),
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
    if (draft != null) return _buildBackdrop(context, draft, child);
    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (context, config, body) =>
          _buildBackdrop(context, config, body!),
      child: child,
    );
  }

  Widget _buildBackdrop(
    BuildContext context,
    AppearanceConfigDto config,
    Widget body,
  ) {
    final Brightness platformBrightness = MediaQuery.platformBrightnessOf(
      context,
    );
    final Color? systemAccent = LunaMonetService.systemAccent.value;
    final LunaResolvedTheme? scoped = LunaThemeScope.maybeOf(context);
    final bool hasChatSeed =
        isChat && config.monetEnabled && config.chatWallpaperSeed != 0;
    final LunaResolvedTheme baseResolved = preview != null ||
            scoped == null ||
            hasChatSeed
        ? LunaThemeResolver.resolve(
            config,
            platformBrightness: platformBrightness,
            systemAccent: systemAccent,
            preferChatWallpaper: isChat,
          )
        : scoped;
    final Color baseColor = isChat
        ? baseResolved.chatBackgroundColor
        : baseResolved.homeBackgroundColor;
    final imagePath = isChat
        ? config.chatBgImagePath
        : config.settingsBgImagePath;
    return LunaWallpaperAvailability(
      path: imagePath,
      builder: (context, existingPath) {
        final Brightness canvasBrightness = existingPath != null
            ? baseResolved.brightness
            : (LunaColors.isLight(baseColor)
                  ? Brightness.light
                  : Brightness.dark);
        final LunaResolvedTheme effectiveResolved =
            canvasBrightness == baseResolved.brightness
            ? baseResolved
            : LunaThemeResolver.resolve(
                config,
                platformBrightness: platformBrightness,
                systemAccent: systemAccent,
                preferChatWallpaper: isChat,
                brightnessOverride: canvasBrightness,
              );
        final Widget content = _buildBackground(
          context,
          body,
          baseColor: baseColor,
          imagePath: existingPath,
        );
        final Widget surfaced = prism.SurfaceScope(
          level: prism.SurfaceLevel.page,
          child: isChat && preview == null
              ? LunaThemeCrossFade(
                  surfaceStyle: effectiveResolved.surfaceStyle,
                  prismTheme: effectiveResolved.prismTheme,
                  child: content,
                )
              : content,
        );
        Widget themed = LunaThemeScope(
          resolved: effectiveResolved,
          child: prism.Theme(
            data: effectiveResolved.prismTheme,
            child: scoped != null || preview != null
                ? Theme(
                    data: effectiveResolved.materialTheme,
                    child: surfaced,
                  )
                : surfaced,
          ),
        );
        if (Localizations.of<prism.UiLocalizations>(
              context,
              prism.UiLocalizations,
            ) ==
            null) {
          themed = Localizations.override(
            context: context,
            delegates: lunaLocalizationsDelegates,
            child: themed,
          );
        }
        return themed;
      },
    );
  }

  Widget _buildBackground(
    BuildContext context,
    Widget body, {
    required Color baseColor,
    required String? imagePath,
  }) {
    final hasImage = imagePath != null;
    final reduceMotion = MediaQuery.disableAnimationsOf(context);
    return AnnotatedRegion<SystemUiOverlayStyle>(
      value: !hasImage && LunaColors.isLight(baseColor)
          ? lunaLightUiOverlayStyle
          : lunaDarkUiOverlayStyle,
      child: LunaBackdropStyle(
        solidColor: hasImage ? null : baseColor,
        adaptiveGlass: isChat || adaptiveGlass,
        child: AnimatedContainer(
          duration: preview == null && !reduceMotion
              ? const Duration(milliseconds: 320)
              : Duration.zero,
          curve: LunaGlassMotion.ease,
          color: baseColor,
          child: Stack(
            fit: StackFit.expand,
            children: <Widget>[
              AnimatedSwitcher(
                duration: reduceMotion
                    ? Duration.zero
                    : const Duration(milliseconds: 340),
                switchInCurve: LunaGlassMotion.ease,
                switchOutCurve: LunaGlassMotion.ease,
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
  /// the composer or dock on screens without a page header.
  auto,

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

  static Color foregroundOf(
    BuildContext context, {
    required bool emphasized,
  }) {
    if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard) {
      final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
      return emphasized ? scheme.onErrorContainer : scheme.onSurface;
    }
    return LunaBackdropStyle.glassForegroundOf(context);
  }

  @override
  Widget build(BuildContext context) {
    if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard) {
      return DecoratedBox(
        decoration: ShapeDecoration(
          color: LunaSurface.floatingFillOf(context, emphasized: emphasized),
          shape: prism.AppShape.full.copyWith(
            side: LunaSurface.floatingBorderSideOf(
              context,
              emphasized: emphasized,
              alwaysOnPureBlack: true,
            ),
          ),
          shadows: LunaSurface.floatingShadowsOf(context),
        ),
        child: child,
      );
    }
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
    this.onBack,
    this.backButtonKey,
    this.backRimAngleRad = -0.26,
    this.trailing,
    this.trailingWidth = 46,
    this.alignTitleStart = false,
  });

  final String title;
  final VoidCallback? onBack;
  final Key? backButtonKey;
  final double backRimAngleRad;
  final Widget? trailing;
  final double trailingWidth;
  final bool alignTitleStart;

  static const Key titleToastCapsuleKey = Key('luna_header_title_toast');

  @override
  State<LunaGlassPageHeader> createState() => _LunaGlassPageHeaderState();
}

class _LunaGlassPageHeaderState extends State<LunaGlassPageHeader>
    with TickerProviderStateMixin, LiquidGlassShaderState<LunaGlassPageHeader> {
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
  double _toastWidth = 76.0;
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
    final safe = MediaQuery.paddingOf(context);
    return (screenW - safe.horizontal - 32 - 2 * _titleInset).clamp(
      76.0,
      290.0,
    );
  }

  double get _titleInset {
    if (widget.onBack == null && widget.trailing == null) return 4.0;
    return math.max(widget.onBack == null ? 0.0 : 46.0, widget.trailingWidth) +
        12.0;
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
      _toastWidth = targetW;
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
    final double titleW =
        (measureLunaTextWidth(widget.title, _titleStyle) + 24.0).clamp(
          76.0,
          180.0,
        );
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
        final titleStyle = _titleStyle.copyWith(
          color: pageForeground,
          fontSize: widget.alignTitleStart ? 22.0 : 18.0,
          fontWeight: widget.alignTitleStart
              ? FontWeight.w700
              : FontWeight.w600,
          height: widget.alignTitleStart ? 1.0 : null,
          letterSpacing: widget.alignTitleStart ? 0.3 : 0.4,
          shadows: LunaColors.isLight(pageForeground) ? null : const [],
        );
        final title = Text(
          widget.title,
          style: titleStyle,
          textAlign: widget.alignTitleStart
              ? TextAlign.start
              : TextAlign.center,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        );
        final titleAlignment = widget.alignTitleStart && widget.onBack == null
            ? Alignment.centerLeft
            : Alignment.center;
        final LunaResolvedTheme resolved = LunaThemeScope.of(context);
        final Color veilBase =
            LunaBackdropStyle.solidColorOf(context) ??
            (cfg.settingsBgImagePath.isEmpty &&
                    !LunaColors.isLight(resolved.homeBackgroundColor)
                ? resolved.homeBackgroundColor
                : LunaColors.pureBlack);

        return Stack(
          clipBehavior: Clip.none,
          children: <Widget>[
            // Keep top status-bar & header zone clean with a smooth fade so
            // scrolling cards dissolve cleanly underneath the floating title.
            Positioned(
              left: 0.0,
              right: 0.0,
              top: 0.0,
              height: topInset + 72.0,
              child: IgnorePointer(
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    gradient: LinearGradient(
                      begin: Alignment.topCenter,
                      end: Alignment.bottomCenter,
                      colors: <Color>[
                        veilBase.withValues(alpha: 0.98),
                        veilBase.withValues(alpha: 0.92),
                        veilBase.withValues(alpha: 0.72),
                        veilBase.withValues(alpha: 0.28),
                        veilBase.withValues(alpha: 0.0),
                      ],
                      stops: const <double>[0.0, 0.56, 0.76, 0.90, 1.0],
                    ),
                  ),
                ),
              ),
            ),
            Padding(
              padding: EdgeInsets.fromLTRB(
                16.0 + MediaQuery.paddingOf(context).left,
                topInset + 10.0,
                16.0 + MediaQuery.paddingOf(context).right,
                12.0,
              ),
              child: SizedBox(
                width: double.infinity,
                height: 46.0,
                child: Stack(
                  alignment: Alignment.center,
                  children: <Widget>[
                    if (widget.onBack != null)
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
                          onTap: widget.onBack!,
                          child: LunaGlyph.backArrow(
                            size: 21.0,
                            color: glassForeground,
                          ),
                        ),
                      ),
                    // Center (or start-aligned tab) title that fluidly
                    // liquid-morphs into a refractive Liquid Glass capsule.
                    Padding(
                      padding: widget.alignTitleStart && widget.onBack == null
                          ? EdgeInsets.only(
                              left: 4.0,
                              right: widget.trailing == null
                                  ? 4.0
                                  : widget.trailingWidth + 12.0,
                            )
                          : EdgeInsets.symmetric(horizontal: _titleInset),
                      child: AnimatedBuilder(
                        animation: _paintListenable,
                        child: widget.alignTitleStart && widget.onBack == null
                            ? Align(
                                alignment: Alignment.centerLeft,
                                child: title,
                              )
                            : title,
                        builder: (BuildContext context, Widget? title) {
                          final double rawMorph = _morphController.value;
                          final double morph = rawMorph.clamp(0.0, 1.0);
                          if (morph <= 0.004 && !_toastActive) {
                            return title!;
                          }

                          final double maxW = _maxSafeWidth();
                          final double capsuleW = _widthController.value.clamp(
                            76.0,
                            maxW + 12.0,
                          );
                          final double textLayoutW = math.min(
                            _toastWidth,
                            maxW,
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
                          final double toastTextOpacity = math.min(
                            ((morph - 0.32) / 0.53).clamp(0.0, 1.0),
                            ((capsuleW - textLayoutW + 12.0) / 12.0).clamp(
                              0.0,
                              1.0,
                            ),
                          );

                          return Stack(
                            alignment: titleAlignment,
                            children: <Widget>[
                              // Keep the toast's anchor when the title fades out.
                              const SizedBox(width: double.infinity),
                              if (titleOpacity > 0.01)
                                IgnorePointer(
                                  child: Opacity(
                                    opacity: titleOpacity,
                                    child: title,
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
                                          // The reveal clips one stable text
                                          // layout instead of reflowing it.
                                          child: OverflowBox(
                                            minWidth: textLayoutW,
                                            maxWidth: textLayoutW,
                                            child: Padding(
                                              padding:
                                                  const EdgeInsets.symmetric(
                                                    horizontal:
                                                        _toastHorizontalPadding,
                                                  ),
                                              child: Center(
                                                child: Opacity(
                                                  opacity: toastTextOpacity,
                                                  child: Text(
                                                    _toastMessage,
                                                    maxLines: 2,
                                                    overflow:
                                                        TextOverflow.ellipsis,
                                                    textAlign: TextAlign.center,
                                                    style: _toastTextStyle
                                                        .copyWith(
                                                          color:
                                                              _LunaToastSurface
                                                                  .foregroundOf(
                                                                    context,
                                                                    emphasized:
                                                                        _toastIsError,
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
                            ],
                          );
                        },
                      ),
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
      } else if (oldWidget.selectedIndex < 0) {
        _posController.value = target;
      } else {
        LunaGlassMotion.settle(
          _posController,
          target,
          disableAnimations: MediaQuery.disableAnimationsOf(context),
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
    final bool hasSelection =
        widget.selectedIndex >= 0 && widget.selectedIndex < count;
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    final duration = LunaGlassMotion.shortDuration(context);

    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
        LunaThemeScope.maybeOf(context) != null;
    final prism.ColorScheme? scheme = isStandard
        ? prism.Theme.of(context).colorScheme
        : null;
    final Color trackColor = scheme != null
        ? context.raisedSurfaceLevel.colorOf(scheme)
        : foreground.withAlpha(0x15);
    final Color pillFill = scheme != null
        ? scheme.primaryContainer
        : widget.accent.withAlpha(0x3D);
    final Color pillOutline = scheme != null
        ? Colors.transparent
        : widget.accent.withAlpha(0x66);
    final Color activeText = scheme != null
        ? scheme.onPrimaryContainer
        : foreground;
    final Color inactiveText = scheme != null
        ? scheme.onSurfaceVariant
        : foreground.withAlpha(0xC2);

    return Container(
      height: widget.height,
      padding: const EdgeInsets.all(2.5),
      decoration: ShapeDecoration(color: trackColor, shape: prism.AppShape.full),
      child: Stack(
        children: <Widget>[
          Positioned.fill(
            child: AnimatedOpacity(
              opacity: hasSelection ? 1 : 0,
              duration: duration,
              curve: LunaGlassMotion.ease,
              child: RepaintBoundary(
                child: CustomPaint(
                  painter: _LunaSegmentHighlight(
                    _posController,
                    count,
                    pillFill,
                    pillOutline,
                  ),
                ),
              ),
            ),
          ),
          Row(
            children: List<Widget>.generate(count, (int i) {
              final bool selected = i == widget.selectedIndex;
              final Widget label = AnimatedDefaultTextStyle(
                duration: duration,
                curve: LunaGlassMotion.ease,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  color: selected ? activeText : inactiveText,
                  fontSize: widget.fontSize,
                  fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
                ),
                child: Center(child: Text(widget.labels[i])),
              );
              return Expanded(
                child: Semantics(
                  selected: selected,
                  button: true,
                  child: prism.PressSurface(
                    fill: const Color(0x00000000),
                    shape: prism.AppShape.full,
                    look: selected ? prism.PressLook.none : prism.PressLook.ink,
                    ringStandsOff: selected,
                    selected: selected,
                    childFills: true,
                    onPressed: () {
                      HapticFeedback.selectionClick();
                      widget.onSelected(i);
                    },
                    child: label,
                  ),
                ),
              );
            }),
          ),
        ],
      ),
    );
  }
}

class _LunaSegmentHighlight extends CustomPainter {
  _LunaSegmentHighlight(
    this.position,
    this.count,
    this.fillColor,
    this.outlineColor,
  ) : _fill = (Paint()..color = fillColor),
      _outline = (Paint()
        ..color = outlineColor
        ..style = PaintingStyle.stroke
        ..strokeWidth = .65),
      super(repaint: position);

  final AnimationController position;
  final int count;
  final Color fillColor;
  final Color outlineColor;
  final Paint _fill;
  final Paint _outline;

  @override
  void paint(Canvas canvas, Size size) {
    final segmentWidth = size.width / count;
    final stretch = (position.velocity.abs() * .018).clamp(0.0, .14);
    final width = math.min(segmentWidth * (1 + stretch), size.width);
    final center = (position.value.clamp(0.0, count - 1.0) + .5) * segmentWidth;
    final left = (center - width * .5).clamp(0.0, size.width - width);
    final pill = RRect.fromRectAndRadius(
      Rect.fromLTWH(left, 0, width, size.height),
      Radius.circular(size.height * .5),
    );
    canvas.drawRRect(pill, _fill);
    if (outlineColor.a > 0) {
      canvas.drawRRect(pill.deflate(.35), _outline);
    }
  }

  @override
  bool shouldRepaint(_LunaSegmentHighlight oldDelegate) =>
      position != oldDelegate.position ||
      count != oldDelegate.count ||
      fillColor != oldDelegate.fillColor ||
      outlineColor != oldDelegate.outlineColor;
}

/// Delicate symmetrically centered horizontal hairline divider inside grouped
/// Liquid Glass cards (strictly equal left/right margins — never offset right).
class LunaGlassCardDivider extends StatelessWidget {
  const LunaGlassCardDivider({super.key, this.indent = 18.0});

  final double indent;

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
        LunaThemeScope.maybeOf(context) != null;
    final Color dividerColor = isStandard
        ? prism.Theme.of(context).colorScheme.outlineVariant.withValues(
            alpha:
                prism.Theme.of(context).colorScheme.brightness ==
                    Brightness.dark
                ? 0.32
                : 0.42,
          )
        : LunaBackdropStyle.glassForegroundOf(context).withAlpha(0x30);
    return Padding(
      padding: EdgeInsets.only(left: indent, right: 18.0),
      child: Divider(
        height: 1.0,
        thickness: 0.65,
        color: dividerColor,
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
    if (!mounted ||
        LunaThemeScope.surfaceStyleOf(context) !=
            LunaSurfaceStyle.liquidGlass) {
      return;
    }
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
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final double dpr = MediaQuery.devicePixelRatioOf(context);
    return ValueListenableBuilder<PersonaLibraryDto>(
      valueListenable: LunaRustBridge.personaLibrary,
      builder: (BuildContext context, PersonaLibraryDto library, _) {
        final CharacterCardDto realActive = LunaRustBridge.activeCharacterCard;
        final CharacterCardDto active = _optimisticCard ?? realActive;
        final double targetH = _targetDropletHeight(library.cards.length);
        final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
        final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
        final Color accent = isStandard ? scheme.primary : foreground;

        final Widget barRowContent = Padding(
          padding: const EdgeInsets.symmetric(horizontal: 18.0),
          child: Row(
            children: <Widget>[
              SizedBox(
                width: 22.0,
                child: Center(
                  child: LunaGlyph.sparkleStar(
                    size: 19.5,
                    color: isStandard ? scheme.primary : foreground,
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
                  transitionBuilder: (Widget child, Animation<double> anim) {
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
                    key: ValueKey<String>('${active.id}_${active.name}'),
                    alignment: Alignment.centerRight,
                    child: Text(
                      active.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      textAlign: TextAlign.end,
                      style: TextStyle(
                        color: isStandard
                            ? scheme.onSurfaceVariant
                            : foreground,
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
                  color: isStandard
                      ? scheme.onSurfaceVariant.withValues(alpha: 0.72)
                      : foreground.withAlpha(0xAA),
                ),
              ),
            ],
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
            prism.PressSurface(
              fill: const Color(0x00000000),
              shape: const RoundedRectangleBorder(),
              inkColor: foreground,
              onPressed: () => _pickCard(card),
              child: SizedBox(
                height: _rowHeight,
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 18.0),
                  child: Row(
                    children: <Widget>[
                      LunaGlyph.sparkleStar(
                        size: 15.0,
                        color: selected
                            ? accent
                            : (isStandard
                                  ? scheme.onSurfaceVariant.withValues(
                                      alpha: 0.65,
                                    )
                                  : foreground.withAlpha(0x75)),
                        filled: selected,
                      ),
                      const SizedBox(width: 11.0),
                      Expanded(
                        child: Text(
                          card.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            color: selected && isStandard
                                ? scheme.primary
                                : foreground,
                            fontSize: 14.2,
                            fontWeight: selected
                                ? FontWeight.w700
                                : FontWeight.w400,
                          ),
                        ),
                      ),
                      if (selected) LunaGlyph.check(size: 16.0, color: accent),
                    ],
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
            prism.PressSurface(
              fill: const Color(0x00000000),
              shape: const RoundedRectangleBorder(),
              inkColor: foreground,
              onPressed: _handleCreateNew,
              child: SizedBox(
                height: _rowHeight,
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 18.0),
                  child: Row(
                    children: <Widget>[
                      LunaGlyph.plus(size: 15.0, color: accent),
                      const SizedBox(width: 11.0),
                      Text(
                        '新建角色卡',
                        style: TextStyle(
                          color: isStandard ? scheme.primary : foreground,
                          fontSize: 14.0,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          );
        }

        final Widget cachedDropletList = RepaintBoundary(
          child: ClipRRect(
            key: LunaCurrentPersonaDropletBar.dropletListKey,
            borderRadius: BorderRadius.circular(prism.AppCorner.xl),
            child: SingleChildScrollView(
              padding: const EdgeInsets.symmetric(vertical: 6.0),
              physics: const BouncingScrollPhysics(),
              child: Column(mainAxisSize: MainAxisSize.min, children: listRows),
            ),
          ),
        );

        if (isStandard) {
          final Widget headerCard = SizedBox(
            height: _barHeight,
            child: LunaSurface(
              borderRadius: prism.AppCorner.xl,
              onTap: _toggle,
              child: KeyedSubtree(
                key:
                    widget.barKey ??
                    LunaCurrentPersonaDropletBar.defaultBarKey,
                child: barRowContent,
              ),
            ),
          );
          final Widget dropdownCard = LunaSurface(
            borderRadius: prism.AppCorner.xl,
            child: cachedDropletList,
          );
          return AnimatedBuilder(
            animation: _dropletController,
            child: dropdownCard,
            builder: (BuildContext context, Widget? listCard) {
              final double rawT = _dropletController.value;
              final double clampedT = rawT.clamp(0.0, 1.0);
              final double extraH =
                  (targetH + _dropletGap) * rawT.clamp(0.0, 1.04);
              final double contentOpacity = ((clampedT - 0.14) / 0.56).clamp(
                0.0,
                1.0,
              );
              final double contentScale = (0.94 + 0.06 * clampedT).clamp(
                0.92,
                1.02,
              );
              return SizedBox(
                height: _barHeight + extraH,
                child: Stack(
                  clipBehavior: Clip.none,
                  children: <Widget>[
                    Positioned(
                      left: 0.0,
                      right: 0.0,
                      top: 0.0,
                      height: _barHeight,
                      child: headerCard,
                    ),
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
                              child: listCard,
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              );
            },
          );
        }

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
              child: prism.PressSurface(
                key:
                    widget.barKey ??
                    LunaCurrentPersonaDropletBar.defaultBarKey,
                fill: const Color(0x00000000),
                shape: const RoundedRectangleBorder(),
                inkColor: foreground,
                onPressed: _toggle,
                child: barRowContent,
              ),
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
/// - On canvas/tab views, floats cleanly above the bottom input bar or dock.
class _LunaToastManager {
  _LunaToastManager._();

  static OverlayEntry? _entry;
  static GlobalKey<_LunaLiquidToastBannerState>? _bannerKey;
  static ModalRoute<dynamic>? _ownerRoute;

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

    final Color? backdrop = LunaBackdropStyle.solidColorOf(context);
    final bool adaptive =
        LunaBackdropStyle.glassToneOf(context) != LunaGlassTone.darkOverLight;
    final LunaResolvedTheme resolved = LunaThemeScope.of(context);
    final ModalRoute<dynamic>? route = ModalRoute.of(context);

    final _LunaLiquidToastBannerState? active = _bannerKey?.currentState;
    if (_entry != null &&
        active != null &&
        active.mounted &&
        active.widget.anchor == anchor) {
      _ownerRoute = route;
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
    _ownerRoute = route;
    late final OverlayEntry entry;
    entry = OverlayEntry(
      builder: (BuildContext ctx) => LunaThemeScope(
        resolved: resolved,
        child: prism.Theme(
          data: resolved.prismTheme,
          child: LunaBackdropStyle(
            solidColor: backdrop,
            adaptiveGlass: adaptive,
            child: _LunaLiquidToastBanner(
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
          ),
        ),
      ),
    );
    _entry = entry;
    overlay.insert(entry);
  }

  static void dismiss() {
    final bool inBuildOrFinalize =
        SchedulerBinding.instance.schedulerPhase ==
        SchedulerPhase.persistentCallbacks;
    if (inBuildOrFinalize) {
      // Called from a departing page's dispose() during finalizeTree():
      // preserve any floating toast owned by the currently active route so
      // popping a sub-page does not kill or lock the parent's fresh toast.
      final OverlayEntry? staleEntry =
          (_ownerRoute != null && _ownerRoute!.isCurrent) ? null : _entry;
      SchedulerBinding.instance.addPostFrameCallback((_) {
        _LunaHeaderToastRegistry.dismissAll();
        if (staleEntry != null && identical(_entry, staleEntry)) {
          final _LunaLiquidToastBannerState? active = _bannerKey?.currentState;
          if (active != null && active.mounted) {
            active.dismissNow();
          } else {
            _disposeEntry();
          }
        }
      });
      return;
    }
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
    _ownerRoute = null;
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
      duration: const Duration(milliseconds: 220),
      reverseDuration: const Duration(milliseconds: 160),
    );
    LunaGlassMotion.settle(_progress, 1.0);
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
    if (_progress.value < 1.0) LunaGlassMotion.settle(_progress, 1.0);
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
    _isDismissing = true;
    _hideTimer?.cancel();
    if (SchedulerBinding.instance.schedulerPhase !=
        SchedulerPhase.persistentCallbacks) {
      setState(() {});
    } else {
      SchedulerBinding.instance.addPostFrameCallback((_) {
        if (mounted) setState(() {});
      });
    }
    LunaGlassMotion.settle(
      _progress,
      0.0,
      reverse: true,
      disableAnimations: MediaQuery.disableAnimationsOf(context),
    ).whenCompleteOrCancel(() {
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
    final double safeBottom = MediaQuery.paddingOf(context).bottom;
    final double keyboard = MediaQuery.viewInsetsOf(context).bottom;
    final bool reduceMotion = MediaQuery.disableAnimationsOf(context);
    final Color foreground = _LunaToastSurface.foregroundOf(
      context,
      emphasized: _emphasized,
    );
    final double bottom = math.max(keyboard, safeBottom) + 92.0;

    return Positioned(
      left: 24.0,
      right: 24.0,
      bottom: bottom,
      child: IgnorePointer(
        ignoring: _isDismissing,
        child: Center(
          child: AnimatedBuilder(
            animation: _progress,
            builder: (context, child) {
              final double v = _progress.value.clamp(0.0, 1.0);
              final remaining = 1.0 - v;
              return Opacity(
                opacity: v,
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
                              style: _toastTextStyle.copyWith(
                                color: foreground,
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

class LunaSettingsRow extends StatelessWidget {
  const LunaSettingsRow({
    super.key,
    this.rowKey,
    this.icon,
    this.leading,
    required this.title,
    this.titleColor,
    this.subtitle,
    this.trailingText,
    this.trailing,
    this.highlightValue = false,
    this.verticalPadding = 17,
    this.actions = const [],
    this.showChevron = true,
    this.chevronProgress,
    required this.onTap,
  }) : assert(icon != null || leading != null);

  final Key? rowKey;
  final Widget Function(Color)? icon;
  final Widget? leading;
  final String title;
  final Color? titleColor;
  final String? subtitle;
  final String? trailingText;
  final Widget? trailing;
  final bool highlightValue;
  final double verticalPadding;
  final List<Widget> actions;
  final bool showChevron;
  final Animation<double>? chevronProgress;
  final VoidCallback? onTap;

  static const double _actionSize = 40;

  @override
  Widget build(BuildContext context) {
    final value = trailingText?.trim() ?? '';
    final sub = subtitle?.trim() ?? '';
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
        LunaThemeScope.maybeOf(context) != null;
    final prism.ColorScheme? scheme = isStandard
        ? prism.Theme.of(context).colorScheme
        : null;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color secondaryColor = scheme != null
        ? scheme.onSurfaceVariant
        : foreground.withAlpha(0x9E);
    final Color valueColor = highlightValue
        ? (scheme != null ? scheme.primary : foreground)
        : (scheme != null
              ? scheme.onSurfaceVariant
              : foreground.withAlpha(0xB8));
    final Color chevronColor = scheme != null
        ? scheme.onSurfaceVariant.withValues(alpha: 0.72)
        : foreground.withAlpha(0xA8);
    final progress = chevronProgress;
    final chevron = LunaGlyph.chevronRight(
      size: 16.0,
      color: chevronColor,
    );
    final Widget? resolvedLeading = leading;
    final bool hasLeadingSlot =
        resolvedLeading == null ||
        resolvedLeading is! SizedBox ||
        (resolvedLeading.width ?? 0) > 0 ||
        (resolvedLeading.height ?? 0) > 0;

    return prism.PressSurface(
      key: rowKey,
      fill: const Color(0x00000000),
      shape: const RoundedRectangleBorder(),
      inkColor: foreground,
      inert: onTap == null,
      showsHover: onTap != null,
      onPressed: onTap == null
          ? null
          : () {
              HapticFeedback.selectionClick();
              onTap!();
            },
      child: SizedBox(
        width: double.infinity,
        child: Padding(
          padding: EdgeInsets.symmetric(
            horizontal: 18,
            vertical: verticalPadding,
          ),
          child: LayoutBuilder(
            builder: (context, constraints) {
              final double availW = constraints.maxWidth.isFinite
                  ? constraints.maxWidth
                  : 300.0;
              final double trailingMaxW = math.max(
                48.0,
                (availW - _actionSize * actions.length - 120.0) * 0.48,
              );
              return Row(
                mainAxisSize: MainAxisSize.max,
                children: <Widget>[
                  if (hasLeadingSlot) ...[
                    resolvedLeading ??
                        SizedBox(
                          width: 22,
                          child: Center(
                            child: icon!(titleColor ?? foreground),
                          ),
                        ),
                    const SizedBox(width: 12),
                  ],
                  Expanded(
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        Text(
                          title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            color: titleColor ?? foreground,
                            fontSize: 15.5,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                        if (sub.isNotEmpty) ...[
                          const SizedBox(height: 2),
                          Text(
                            sub,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              color: secondaryColor,
                              fontSize: 12.5,
                            ),
                          ),
                        ],
                      ],
                    ),
                  ),
                  if (actions.isNotEmpty) ...[
                    const SizedBox(width: 4),
                    for (final action in actions)
                      SizedBox.square(
                        dimension: _actionSize,
                        child: action,
                      ),
                  ],
                  if (value.isNotEmpty) ...[
                    const SizedBox(width: 8),
                    ConstrainedBox(
                      constraints: BoxConstraints(maxWidth: trailingMaxW),
                      child: Text(
                        value,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        textAlign: TextAlign.end,
                        style: TextStyle(
                          color: valueColor,
                          fontSize: 13.5,
                          fontWeight: highlightValue
                              ? FontWeight.w600
                              : FontWeight.w400,
                        ),
                      ),
                    ),
                  ],
                  if (showChevron) ...[
                    const SizedBox(width: 6),
                    if (progress == null)
                      chevron
                    else
                      RotationTransition(
                        turns: progress.drive(Tween(begin: 0.0, end: .25)),
                        child: chevron,
                      ),
                  ],
                  ?trailing,
                ],
              );
            },
          ),
        ),
      ),
    );
  }
}
