part of '../luna_surface.dart';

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

