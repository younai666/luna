part of '../luna_cute_controls.dart';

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
