part of '../luna_cute_controls.dart';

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
        final bool isStandard =
            resolved.surfaceStyle == LunaSurfaceStyle.standard;
        final Color? solidBackdrop = LunaBackdropStyle.solidColorOf(context);
        final bool solidStandardVeil = isStandard && solidBackdrop != null;
        final Color veilBase =
            solidBackdrop ??
            (cfg.settingsBgImagePath.isEmpty &&
                    !LunaColors.isLight(resolved.homeBackgroundColor)
                ? resolved.homeBackgroundColor
                : LunaColors.pureBlack);
        final double veilHeight = solidStandardVeil
            ? topInset + 96.0
            : topInset + 84.0;
        final double solidEnd = ((topInset + 68.0) / veilHeight).clamp(
          0.0,
          0.95,
        );

        return Stack(
          clipBehavior: Clip.none,
          children: <Widget>[
            // Keep top status-bar & header zone clean with a smooth fade so
            // scrolling cards dissolve cleanly underneath the floating title.
            Positioned(
              left: 0.0,
              right: 0.0,
              top: 0.0,
              height: veilHeight,
              child: IgnorePointer(
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    gradient: solidStandardVeil
                        ? LinearGradient(
                            begin: Alignment.topCenter,
                            end: Alignment.bottomCenter,
                            colors: <Color>[
                              veilBase,
                              veilBase,
                              veilBase.withValues(alpha: 0.86),
                              veilBase.withValues(alpha: 0.42),
                              veilBase.withValues(alpha: 0.0),
                            ],
                            stops: <double>[
                              0.0,
                              solidEnd,
                              solidEnd + (1.0 - solidEnd) * 0.35,
                              solidEnd + (1.0 - solidEnd) * 0.70,
                              1.0,
                            ],
                          )
                        : LinearGradient(
                            begin: Alignment.topCenter,
                            end: Alignment.bottomCenter,
                            colors: <Color>[
                              veilBase.withValues(alpha: 0.98),
                              veilBase.withValues(alpha: 0.92),
                              veilBase.withValues(alpha: 0.70),
                              veilBase.withValues(alpha: 0.28),
                              veilBase.withValues(alpha: 0.0),
                            ],
                            stops: const <double>[0.0, 0.52, 0.74, 0.88, 1.0],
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
