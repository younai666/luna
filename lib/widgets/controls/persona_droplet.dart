part of '../luna_cute_controls.dart';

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
