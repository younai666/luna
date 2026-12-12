part of 'luna_chat_feed.dart';

class _SwipeToReply extends StatefulWidget {
  const _SwipeToReply({
    required this.leadingBubble,
    required this.onReply,
    required this.child,
  });

  final bool leadingBubble;
  final VoidCallback onReply;
  final Widget child;

  @override
  State<_SwipeToReply> createState() => _SwipeToReplyState();
}

class _SwipeToReplyState extends State<_SwipeToReply>
    with TickerProviderStateMixin {
  static const _threshold = 48.0;
  static const _spring = SpringDescription(
    mass: 1,
    stiffness: 460,
    damping: 37,
  );
  AnimationController? _settling;
  double _distance = 0;
  double _drag = 0;
  bool _ticked = false;

  @override
  void dispose() {
    _settling?.dispose();
    super.dispose();
  }

  void _start(DragStartDetails _) {
    _settling?.dispose();
    _settling = null;
    _drag = _distance.clamp(0, _threshold);
    _ticked = false;
  }

  void _update(DragUpdateDetails details) {
    _drag = (_drag - details.delta.dx).clamp(0, 140);
    final excess = math.max(0.0, _drag - _threshold);
    setState(() {
      _distance = math.min(_drag, _threshold) + 18 * excess / (excess + 30);
    });
    if (_drag >= _threshold && !_ticked) {
      _ticked = true;
      HapticFeedback.selectionClick();
    }
  }

  void _settle(double velocity) {
    if (_distance == 0) return;
    if (MediaQuery.disableAnimationsOf(context)) {
      setState(() => _distance = 0);
      return;
    }
    final controller = AnimationController.unbounded(
      vsync: this,
      value: _distance,
    );
    _settling = controller;
    controller.addListener(() => setState(() => _distance = controller.value));
    controller
        .animateWith(
          SpringSimulation(_spring, _distance, 0, velocity.clamp(-360, 0)),
        )
        .whenComplete(() {
          if (mounted && identical(_settling, controller)) {
            _settling = null;
            controller.dispose();
            setState(() => _distance = 0);
          }
        });
  }

  void _end(DragEndDetails details) {
    _settle(-(details.primaryVelocity ?? 0));
    if (_drag >= _threshold) widget.onReply();
  }

  @override
  Widget build(BuildContext context) {
    final distance = math.max(0.0, _distance);
    final progress = (distance / _threshold).clamp(0.0, 1.0);
    final bool ready = _drag >= _threshold;
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme? scheme = isStandard
        ? prism.Theme.of(context).colorScheme
        : null;
    final ink = LunaBackdropStyle.pageForegroundOf(context);
    final Color badgeFill = isStandard
        ? (ready
              ? scheme!.primaryContainer
              : LunaSurface.floatingFillOf(context))
        : ink.withAlpha(36);
    final Color badgeInk = isStandard
        ? (ready ? scheme!.onPrimaryContainer : scheme!.onSurface)
        : ink;
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      dragStartBehavior: DragStartBehavior.down,
      onHorizontalDragStart: _start,
      onHorizontalDragUpdate: _update,
      onHorizontalDragEnd: _end,
      onHorizontalDragCancel: () => _settle(0),
      child: Stack(
        clipBehavior: Clip.none,
        children: [
          if (progress > 0.08)
            Positioned(
              right: 6,
              top: 0,
              bottom: 0,
              child: IgnorePointer(
                child: Center(
                  child: Opacity(
                    opacity: progress,
                    child: Transform.scale(
                      scale: 0.86 + 0.14 * progress + (ready ? 0.06 : 0.0),
                      child: AnimatedContainer(
                        duration: MediaQuery.disableAnimationsOf(context)
                            ? Duration.zero
                            : const Duration(milliseconds: 140),
                        curve: Curves.easeOutCubic,
                        width: 32,
                        height: 32,
                        decoration: BoxDecoration(
                          color: badgeFill,
                          shape: BoxShape.circle,
                          boxShadow: isStandard
                              ? LunaSurface.floatingShadowsOf(context)
                              : null,
                        ),
                        child: Center(
                          child: LunaGlyph.reply(size: 18, color: badgeInk),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
          Transform.translate(
            // The leading bubble has only the feed's 16 dp gutter to move into.
            offset: Offset(
              widget.leadingBubble ? -distance * 0.2 : -distance,
              0,
            ),
            child: widget.child,
          ),
        ],
      ),
    );
  }
}
