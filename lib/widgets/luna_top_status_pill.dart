import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/services.dart';

import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';

/// Live activity state shown inside the top-center Liquid Glass pill.
enum LunaTopPillStatus {
  idle,
  typing,
  searchingAlbum,
}

/// Top-center Dynamic Liquid Glass status capsule on Luna's chat canvas.
///
/// - At rest: displays the active character's display name (`remarkName` if
///   configured, otherwise `name`) inside a chubby, symmetrically sized
///   Liquid Glass pill with **0% idle GPU/CPU ticks**.
/// - While composing replies (`typing`) or generating an image/GIF
///   (`searchingAlbum`): smoothly stretches horizontally via physical spring
///   dynamics while liquid-morphing the label into `对方正在输入中` or
///   `对方正在寻找相册` with gentle breathing droplet dots.
/// - Tapping the pill delivers tactile liquid-jelly squish, optical refraction
///   ripple, haptic feedback, and a rare hidden floating-hearts easter egg.
class LunaTopStatusLiquidPill extends StatefulWidget {
  const LunaTopStatusLiquidPill({
    super.key,
    required this.displayName,
    required this.isTyping,
    required this.accentColor,
    this.status,
    this.customStatusText,
    this.height = 44.0,
    this.minWidth = 96.0,
    this.maxWidth = 236.0,
    this.heartEasterEggChance = 0.18,
    this.onTap,
  });

  final String displayName;
  final bool isTyping;
  final LunaTopPillStatus? status;
  final String? customStatusText;
  final Color accentColor;
  final double height;
  final double minWidth;
  final double maxWidth;
  final double heartEasterEggChance;
  final VoidCallback? onTap;

  static const String typingLabel = '对方正在输入中';
  static const String searchingAlbumLabel = '对方正在寻找相册';

  LunaTopPillStatus get effectiveStatus =>
      status ?? (isTyping ? LunaTopPillStatus.typing : LunaTopPillStatus.idle);

  @override
  State<LunaTopStatusLiquidPill> createState() =>
      _LunaTopStatusLiquidPillState();
}

class _LunaTopStatusLiquidPillState extends State<LunaTopStatusLiquidPill>
    with TickerProviderStateMixin {
  static const SpringDescription _expandSpring = SpringDescription(
    mass: 1.0,
    stiffness: 230.0,
    damping: 20.5,
  );
  static const SpringDescription _contractSpring = SpringDescription(
    mass: 1.0,
    stiffness: 265.0,
    damping: 24.5,
  );
  static const SpringDescription _tapPressSpring = SpringDescription(
    mass: 1.0,
    stiffness: 520.0,
    damping: 28.0,
  );
  static const SpringDescription _tapReleaseSpring = SpringDescription(
    mass: 1.0,
    stiffness: 310.0,
    damping: 16.5,
  );
  static const Tolerance _widthTolerance = Tolerance(
    distance: 0.12,
    velocity: 0.4,
  );
  static const Tolerance _morphTolerance = Tolerance(
    distance: 0.002,
    velocity: 0.01,
  );

  static const TextStyle _nameTextStyle = TextStyle(
    color: LunaColors.pureWhite,
    fontSize: 14.5,
    fontWeight: FontWeight.w600,
    letterSpacing: 0.25,
    height: 1.15,
  );

  static const TextStyle _statusTextStyle = TextStyle(
    color: LunaColors.primaryText,
    fontSize: 13.8,
    fontWeight: FontWeight.w500,
    letterSpacing: 0.2,
    height: 1.15,
  );

  final GlobalKey _pillBoxKey = GlobalKey();
  final math.Random _rng = math.Random();
  final List<OverlayEntry> _activeHeartOverlays = <OverlayEntry>[];

  late final AnimationController _widthController;
  late final AnimationController _morphController;
  late final AnimationController _pulseController;
  late final AnimationController _tapPressController;
  late final AnimationController _tapRippleController;
  late final Listenable _paintListenable;

  ui.FragmentProgram? _program;
  ui.FragmentShader? _shader;
  String _activeStatusText = LunaTopStatusLiquidPill.typingLabel;
  Offset? _tapTouchLocal;
  bool _hasMeasuredInitialWidth = false;

  String _labelForStatus(LunaTopPillStatus status, {String? customText}) {
    if (status == LunaTopPillStatus.idle) {
      return _activeStatusText;
    }
    final String trimmed = (customText ?? widget.customStatusText ?? '').trim();
    if (trimmed.isNotEmpty) {
      return trimmed;
    }
    switch (status) {
      case LunaTopPillStatus.typing:
        return LunaTopStatusLiquidPill.typingLabel;
      case LunaTopPillStatus.searchingAlbum:
        return LunaTopStatusLiquidPill.searchingAlbumLabel;
      case LunaTopPillStatus.idle:
        return _activeStatusText;
    }
  }

  @override
  void initState() {
    super.initState();
    final LunaTopPillStatus initialStatus = widget.effectiveStatus;
    if (initialStatus != LunaTopPillStatus.idle) {
      _activeStatusText = _labelForStatus(initialStatus);
    }
    final double initialWidth = _computeTargetWidth(
      displayName: widget.displayName,
      status: initialStatus,
      maxWidth: widget.maxWidth,
    );
    _hasMeasuredInitialWidth = true;

    _widthController = AnimationController.unbounded(
      vsync: this,
      value: initialWidth,
    );
    _morphController = AnimationController.unbounded(
      vsync: this,
      value: initialStatus != LunaTopPillStatus.idle ? 1.0 : 0.0,
    );
    _pulseController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 1350),
    );
    _tapPressController = AnimationController.unbounded(
      vsync: this,
      value: 0.0,
    );
    _tapRippleController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 520),
    );
    if (initialStatus != LunaTopPillStatus.idle) {
      _pulseController.repeat();
    }
    _paintListenable = Listenable.merge(<Listenable>[
      _widthController,
      _morphController,
      _tapPressController,
      _tapRippleController,
    ]);

    _initShader(LiquidGlassShaderCache.cached);
    if (_program == null) {
      LiquidGlassShaderCache.load().then((ui.FragmentProgram? p) {
        if (mounted && p != null) {
          setState(() => _initShader(p));
        }
      });
    }
  }

  void _initShader(ui.FragmentProgram? program) {
    if (program == null || _program == program) return;
    _program = program;
    _shader?.dispose();
    _shader = program.fragmentShader();
  }

  double _measureTextWidth(String text, TextStyle style) {
    final TextPainter tp = TextPainter(
      text: TextSpan(text: text, style: style),
      maxLines: 1,
      textDirection: TextDirection.ltr,
    )..layout();
    final double width = tp.width;
    tp.dispose();
    return width;
  }

  double _computeTargetWidth({
    required String displayName,
    required LunaTopPillStatus status,
    required double maxWidth,
    String? customStatusText,
  }) {
    final String safeName =
        displayName.trim().isEmpty ? 'Luna' : displayName.trim();
    if (status != LunaTopPillStatus.idle) {
      final String label = _labelForStatus(
        status,
        customText: customStatusText,
      );
      final double textW = _measureTextWidth(label, _statusTextStyle);
      return (textW + 58.0).clamp(math.max(widget.minWidth, 112.0), maxWidth);
    }
    final double textW = _measureTextWidth(safeName, _nameTextStyle);
    return (textW + 40.0).clamp(widget.minWidth, maxWidth);
  }

  void _springToWidth(double nextWidth, {required bool expanding}) {
    final double current = _widthController.value;
    if ((current - nextWidth).abs() < 0.25 && !_widthController.isAnimating) {
      _widthController.value = nextWidth;
      return;
    }
    final double vel = _widthController.velocity.clamp(-420.0, 420.0);
    _widthController.animateWith(
      SpringSimulation(
        expanding ? _expandSpring : _contractSpring,
        current,
        nextWidth,
        vel,
        tolerance: _widthTolerance,
      ),
    );
  }

  void _springMorph(bool toActiveStatus) {
    final double start = _morphController.value.clamp(0.0, 1.0);
    final double target = toActiveStatus ? 1.0 : 0.0;
    final double vel = _morphController.velocity.clamp(-4.0, 4.0);
    _morphController.animateWith(
      SpringSimulation(
        toActiveStatus ? _expandSpring : _contractSpring,
        start,
        target,
        vel,
        tolerance: _morphTolerance,
      ),
    );
  }

  void _animateTapPress(bool pressed) {
    final double start = _tapPressController.value.clamp(-0.25, 1.18);
    _tapPressController.animateWith(
      SpringSimulation(
        pressed ? _tapPressSpring : _tapReleaseSpring,
        start,
        pressed ? 1.0 : 0.0,
        pressed ? 2.4 : -2.2,
        tolerance: _morphTolerance,
      ),
    );
  }

  void _handleTapDown(TapDownDetails details) {
    _tapTouchLocal = details.localPosition;
    _animateTapPress(true);
  }

  void _handleTapCancel() {
    _animateTapPress(false);
  }

  void _handleTap() {
    _animateTapPress(false);
    _tapRippleController.forward(from: 0.0);
    final bool triggerHearts =
        widget.heartEasterEggChance > 0.0 &&
        _rng.nextDouble() < widget.heartEasterEggChance;
    if (triggerHearts) {
      HapticFeedback.mediumImpact();
      _spawnFloatingHearts();
    } else {
      HapticFeedback.lightImpact();
    }
    widget.onTap?.call();
  }

  void _spawnFloatingHearts() {
    final OverlayState? overlay = Overlay.maybeOf(context);
    final RenderBox? box =
        _pillBoxKey.currentContext?.findRenderObject() as RenderBox?;
    if (overlay == null || box == null || !box.hasSize) return;

    final Offset originCenter = box.localToGlobal(
      Offset(box.size.width * 0.5, box.size.height * 0.45),
    );
    final int count = 3 + _rng.nextInt(3); // 3..5 dainty hearts
    final List<_HeartParticleSpec> specs = List<_HeartParticleSpec>.generate(
      count,
      (int i) {
        final double spread = (i - (count - 1) * 0.5) * 18.0 +
            (_rng.nextDouble() - 0.5) * 14.0;
        final double rise = 52.0 + _rng.nextDouble() * 44.0;
        final double size = 10.5 + _rng.nextDouble() * 5.5;
        final double swayAmp = 6.0 + _rng.nextDouble() * 8.0;
        final double phase = _rng.nextDouble() * math.pi * 2.0;
        final double delay = i * 0.055;
        final double tilt = (_rng.nextDouble() - 0.5) * 0.42;
        final Color color = <Color>[
          widget.accentColor,
          const Color(0xFFFF8DB8),
          const Color(0xFFFFB2CE),
        ][i % 3];
        return _HeartParticleSpec(
          startDx: spread * 0.45,
          endDx: spread,
          rise: rise,
          size: size,
          swayAmp: swayAmp,
          phase: phase,
          delay: delay,
          tilt: tilt,
          color: color,
        );
      },
    );

    late final OverlayEntry entry;
    entry = OverlayEntry(
      builder: (BuildContext ctx) => _FloatingHeartsOverlay(
        origin: originCenter,
        specs: specs,
        onComplete: () {
          if (_activeHeartOverlays.remove(entry)) {
            entry.remove();
          }
        },
      ),
    );
    _activeHeartOverlays.add(entry);
    overlay.insert(entry);
  }

  @override
  void didUpdateWidget(covariant LunaTopStatusLiquidPill oldWidget) {
    super.didUpdateWidget(oldWidget);
    final LunaTopPillStatus prevStatus = oldWidget.effectiveStatus;
    final LunaTopPillStatus nextStatus = widget.effectiveStatus;
    final bool statusChanged = prevStatus != nextStatus;
    final bool customTextChanged =
        (oldWidget.customStatusText ?? '').trim() !=
        (widget.customStatusText ?? '').trim();
    final bool nameChanged = oldWidget.displayName != widget.displayName;
    final bool boundsChanged = oldWidget.maxWidth != widget.maxWidth;

    if (statusChanged) {
      if (nextStatus != LunaTopPillStatus.idle) {
        _activeStatusText = _labelForStatus(nextStatus);
        if (!_pulseController.isAnimating) {
          _pulseController.repeat();
        }
      } else {
        _pulseController
          ..stop()
          ..value = 0.0;
      }
      _springMorph(nextStatus != LunaTopPillStatus.idle);
    } else if (customTextChanged && nextStatus != LunaTopPillStatus.idle) {
      _activeStatusText = _labelForStatus(nextStatus);
    }

    if (statusChanged ||
        (customTextChanged && nextStatus != LunaTopPillStatus.idle) ||
        nameChanged ||
        boundsChanged) {
      final double nextW = _computeTargetWidth(
        displayName: widget.displayName,
        status: nextStatus,
        maxWidth: widget.maxWidth,
        customStatusText: widget.customStatusText,
      );
      if (!_hasMeasuredInitialWidth) {
        _hasMeasuredInitialWidth = true;
        _widthController.value = nextW;
      } else {
        _springToWidth(nextW, expanding: nextW >= _widthController.value);
      }
    }
  }

  @override
  void dispose() {
    for (final OverlayEntry entry in _activeHeartOverlays) {
      entry.remove();
    }
    _activeHeartOverlays.clear();
    _widthController.dispose();
    _morphController.dispose();
    _pulseController.dispose();
    _tapPressController.dispose();
    _tapRippleController.dispose();
    _shader?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final double dpr = MediaQuery.devicePixelRatioOf(context);
    final double radius = widget.height * 0.5;
    final String safeName =
        widget.displayName.trim().isEmpty ? 'Luna' : widget.displayName.trim();
    final LunaTopPillStatus activeStatus = widget.effectiveStatus;

    return AnimatedBuilder(
      animation: _paintListenable,
      builder: (BuildContext context, _) {
        final double width = _widthController.value.clamp(
          widget.minWidth * 0.88,
          widget.maxWidth + 14.0,
        );
        final double morph = _morphController.value.clamp(0.0, 1.0);
        final double tapP = _tapPressController.value.clamp(-0.22, 1.15);
        final double tapImp = _tapRippleController.value;
        final double tapRipple = (tapImp > 0.001 && tapImp < 0.999)
            ? math.sin(tapImp * math.pi) * math.exp(-tapImp * 2.2)
            : 0.0;

        final double speedNorm =
            (_widthController.velocity.abs() / 360.0).clamp(0.0, 1.0);
        final double liquidRipple = (math.sin(morph * math.pi) * 0.55 +
                speedNorm * 0.45 +
                tapRipple * 0.85)
            .clamp(0.0, 1.0);
        final double liquidPress =
            (speedNorm * 0.24 + tapP.clamp(0.0, 1.0) * 0.78).clamp(0.0, 1.0);

        // Viscoelastic droplet jelly squish on tap press + springy bloom release.
        final double scaleX = 1.0 - 0.055 * tapP + 0.024 * tapRipple;
        final double scaleY = 1.0 - 0.075 * tapP + 0.032 * tapRipple;

        final double nameOpacity = (1.0 - (morph / 0.55).clamp(0.0, 1.0));
        final double nameScale = 1.0 - 0.12 * (morph / 0.55).clamp(0.0, 1.0);

        final double statusProgress = ((morph - 0.22) / 0.68).clamp(0.0, 1.0);
        final double statusOpacity = statusProgress;
        final double statusScale = 0.88 + 0.12 * statusProgress;

        final String semanticLabel = activeStatus == LunaTopPillStatus.idle
            ? safeName
            : _labelForStatus(activeStatus);

        return Semantics(
          liveRegion: true,
          button: true,
          label: semanticLabel,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTapDown: _handleTapDown,
            onTapUp: (_) => _animateTapPress(false),
            onTapCancel: _handleTapCancel,
            onTap: _handleTap,
            child: Transform(
              key: _pillBoxKey,
              alignment: Alignment.center,
              transform: Matrix4.diagonal3Values(scaleX, scaleY, 1.0),
              child: SizedBox(
                width: width,
                height: widget.height,
                child: LiquidGlassBackdrop(
                  shader: _shader,
                  dpr: dpr,
                  repaint: _paintListenable,
                  geometryBuilder: (Size boxSize) => LiquidGlassGeometry(
                    barRect: Rect.fromLTWH(
                      0.5,
                      0.5,
                      math.max(2.0, boxSize.width - 1.0),
                      math.max(2.0, boxSize.height - 1.0),
                    ),
                    barRadius: radius,
                    touchLocal: _tapTouchLocal,
                    press: liquidPress,
                    ripple: liquidRipple,
                    timeRadians: morph * math.pi + tapImp * math.pi * 1.1,
                    rimIntensity: 0.72 + 0.14 * liquidRipple,
                    frostStrength: speedNorm > 0.15 ? 0.0 : 0.36,
                    rimAngleRad: -0.18 + morph * 0.36 + tapRipple * 0.25,
                  ),
                  child: ClipRRect(
                    borderRadius: BorderRadius.circular(radius),
                    child: Stack(
                      alignment: Alignment.center,
                      children: <Widget>[
                        if (nameOpacity > 0.01)
                          Opacity(
                            opacity: nameOpacity,
                            child: Transform.scale(
                              scale: nameScale,
                              child: Padding(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 16.0,
                                ),
                                child: Text(
                                  safeName,
                                  maxLines: 1,
                                  softWrap: false,
                                  overflow: TextOverflow.ellipsis,
                                  style: _nameTextStyle,
                                ),
                              ),
                            ),
                          ),
                        if (statusOpacity > 0.01)
                          Opacity(
                            opacity: statusOpacity,
                            child: Transform.scale(
                              scale: statusScale,
                              child: Padding(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 16.0,
                                ),
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  mainAxisAlignment: MainAxisAlignment.center,
                                  children: <Widget>[
                                    Flexible(
                                      child: AnimatedSwitcher(
                                        duration: const Duration(
                                          milliseconds: 220,
                                        ),
                                        child: Text(
                                          _activeStatusText,
                                          key: ValueKey<String>(
                                            _activeStatusText,
                                          ),
                                          maxLines: 1,
                                          softWrap: false,
                                          overflow: TextOverflow.ellipsis,
                                          style: _statusTextStyle,
                                        ),
                                      ),
                                    ),
                                    const SizedBox(width: 5.0),
                                    _LiquidTypingDots(
                                      animation: _pulseController,
                                      color: widget.accentColor,
                                    ),
                                  ],
                                ),
                              ),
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
      },
    );
  }
}

@immutable
class _HeartParticleSpec {
  const _HeartParticleSpec({
    required this.startDx,
    required this.endDx,
    required this.rise,
    required this.size,
    required this.swayAmp,
    required this.phase,
    required this.delay,
    required this.tilt,
    required this.color,
  });

  final double startDx;
  final double endDx;
  final double rise;
  final double size;
  final double swayAmp;
  final double phase;
  final double delay;
  final double tilt;
  final Color color;
}

class _FloatingHeartsOverlay extends StatefulWidget {
  const _FloatingHeartsOverlay({
    required this.origin,
    required this.specs,
    required this.onComplete,
  });

  final Offset origin;
  final List<_HeartParticleSpec> specs;
  final VoidCallback onComplete;

  @override
  State<_FloatingHeartsOverlay> createState() => _FloatingHeartsOverlayState();
}

class _FloatingHeartsOverlayState extends State<_FloatingHeartsOverlay>
    with SingleTickerProviderStateMixin {
  late final AnimationController _controller = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 980),
  )..addStatusListener((AnimationStatus s) {
      if (s == AnimationStatus.completed) {
        widget.onComplete();
      }
    });

  @override
  void initState() {
    super.initState();
    _controller.forward();
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Positioned.fill(
      child: IgnorePointer(
        child: AnimatedBuilder(
          animation: _controller,
          builder: (BuildContext context, _) {
            return CustomPaint(
              painter: _FloatingHeartsPainter(
                origin: widget.origin,
                specs: widget.specs,
                progress: _controller.value,
              ),
            );
          },
        ),
      ),
    );
  }
}

class _FloatingHeartsPainter extends CustomPainter {
  const _FloatingHeartsPainter({
    required this.origin,
    required this.specs,
    required this.progress,
  });

  final Offset origin;
  final List<_HeartParticleSpec> specs;
  final double progress;

  @override
  void paint(Canvas canvas, Size size) {
    for (final _HeartParticleSpec p in specs) {
      final double localT =
          ((progress - p.delay) / (1.0 - p.delay)).clamp(0.0, 1.0);
      if (localT <= 0.0 || localT >= 1.0) continue;

      final double easedY = Curves.easeOutCubic.transform(localT);
      final double popScale = localT < 0.22
          ? Curves.easeOutBack.transform((localT / 0.22).clamp(0.0, 1.0))
          : 1.0 - 0.18 * ((localT - 0.22) / 0.78);
      final double alpha = localT < 0.14
          ? (localT / 0.14)
          : (localT > 0.62 ? (1.0 - (localT - 0.62) / 0.38) : 1.0);
      if (alpha <= 0.005) continue;

      final double dx = ui.lerpDouble(p.startDx, p.endDx, easedY)! +
          math.sin(localT * math.pi * 2.2 + p.phase) * p.swayAmp * easedY;
      final double dy = -p.rise * easedY;
      final Offset center = origin + Offset(dx, dy);

      canvas.save();
      canvas.translate(center.dx, center.dy);
      canvas.rotate(p.tilt + math.sin(localT * math.pi * 2.0 + p.phase) * 0.12);
      canvas.scale(popScale);

      final double s = p.size;
      final Path heart = Path()
        ..moveTo(0.0, s * 0.36)
        ..cubicTo(
          -s * 0.62,
          -s * 0.08,
          -s * 0.60,
          -s * 0.62,
          0.0,
          -s * 0.24,
        )
        ..cubicTo(
          s * 0.60,
          -s * 0.62,
          s * 0.62,
          -s * 0.08,
          0.0,
          s * 0.36,
        )
        ..close();

      canvas.drawPath(
        heart,
        Paint()
          ..color = p.color.withValues(alpha: (alpha * 0.92).clamp(0.0, 1.0))
          ..isAntiAlias = true,
      );
      canvas.restore();
    }
  }

  @override
  bool shouldRepaint(covariant _FloatingHeartsPainter oldDelegate) =>
      oldDelegate.progress != progress;
}

class _LiquidTypingDots extends StatelessWidget {
  const _LiquidTypingDots({required this.animation, required this.color});

  final Animation<double> animation;
  final Color color;

  @override
  Widget build(BuildContext context) {
    // Keep the original row footprint; give the paint its own bounds for
    // the upward bob and the slight overshoot of the circles.
    return SizedBox(
      width: 19.0,
      height: 4.2,
      child: OverflowBox(
        minWidth: 20.0,
        maxWidth: 20.0,
        minHeight: 8.4,
        maxHeight: 8.4,
        child: RepaintBoundary(
          child: CustomPaint(
            willChange: true,
            painter: _LiquidTypingDotsPainter(
              animation: animation,
              color: color,
              textDirection: Directionality.of(context),
            ),
          ),
        ),
      ),
    );
  }
}

class _LiquidTypingDotsPainter extends CustomPainter {
  _LiquidTypingDotsPainter({
    required this.animation,
    required this.color,
    required this.textDirection,
  }) : super(repaint: animation);

  final Animation<double> animation;
  final Color color;
  final TextDirection textDirection;
  final Paint _paint = Paint();

  @override
  void paint(Canvas canvas, Size size) {
    final double phase = animation.value * math.pi * 2.0;
    final bool isRtl = textDirection == TextDirection.rtl;
    for (int index = 0; index < 3; index++) {
      final double wave = 0.5 + 0.5 * math.sin(phase - index * 0.95);
      final double scale = 0.72 + 0.36 * wave;
      final double centeredX = size.width * 0.5 + (index - 1) * 7.4;
      final double x = isRtl
          ? size.width - centeredX + (index == 0 ? 0.0 : 3.2)
          : centeredX;
      _paint.color = color.withValues(alpha: 0.38 + 0.62 * wave);
      canvas.drawCircle(
        Offset(x, size.height * 0.5 - 1.6 * wave),
        2.1 * scale,
        _paint,
      );
    }
  }

  @override
  bool shouldRepaint(covariant _LiquidTypingDotsPainter oldDelegate) =>
      oldDelegate.animation != animation ||
      oldDelegate.color != color ||
      oldDelegate.textDirection != textDirection;
}
