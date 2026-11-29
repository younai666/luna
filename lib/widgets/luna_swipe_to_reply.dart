part of 'luna_chat_feed.dart';

class _SwipeToReply extends StatefulWidget {
  const _SwipeToReply({
    required this.fromRight,
    required this.onReply,
    required this.child,
  });

  final bool fromRight;
  final VoidCallback? onReply;
  final Widget child;

  @override
  State<_SwipeToReply> createState() => _SwipeToReplyState();
}

class _SwipeToReplyState extends State<_SwipeToReply>
    with SingleTickerProviderStateMixin {
  static const _threshold = 48.0;
  static const _spring = SpringDescription(
    mass: 1,
    stiffness: 460,
    damping: 37,
  );
  late final AnimationController _distance = AnimationController.unbounded(
    vsync: this,
  );
  double _drag = 0;
  bool _ticked = false;

  @override
  void dispose() {
    _distance.dispose();
    super.dispose();
  }

  double get _direction => widget.fromRight ? -1 : 1;

  void _start(DragStartDetails _) {
    _distance.stop();
    _drag = _distance.value.clamp(0, _threshold);
    _ticked = false;
  }

  void _update(DragUpdateDetails details) {
    _drag = (_drag + details.delta.dx * _direction).clamp(0, 140);
    final excess = math.max(0.0, _drag - _threshold);
    _distance.value = math.min(_drag, _threshold) + 18 * excess / (excess + 30);
    if (_drag >= _threshold && !_ticked) {
      _ticked = true;
      HapticFeedback.selectionClick();
    }
  }

  void _settle(double velocity) {
    if (_distance.value == 0) return;
    if (MediaQuery.disableAnimationsOf(context)) {
      _distance.value = 0;
    } else {
      _distance.animateWith(
        SpringSimulation(_spring, _distance.value, 0, velocity.clamp(-360, 0)),
      );
    }
  }

  void _end(DragEndDetails details) {
    _settle((details.primaryVelocity ?? 0) * _direction);
    if (_drag >= _threshold) widget.onReply?.call();
  }

  @override
  Widget build(BuildContext context) {
    final enabled = widget.onReply != null;
    return GestureDetector(
      dragStartBehavior: DragStartBehavior.down,
      onHorizontalDragStart: enabled ? _start : null,
      onHorizontalDragUpdate: enabled ? _update : null,
      onHorizontalDragEnd: enabled ? _end : null,
      onHorizontalDragCancel: enabled ? () => _settle(0) : null,
      child: AnimatedBuilder(
        animation: _distance,
        child: widget.child,
        builder: (context, child) {
          final distance = math.max(0.0, _distance.value);
          final progress = (distance / _threshold).clamp(0.0, 1.0);
          return Stack(
            clipBehavior: Clip.none,
            children: [
              if (progress > 0.08)
                Positioned(
                  left: widget.fromRight ? null : 6,
                  right: widget.fromRight ? 6 : null,
                  top: 0,
                  bottom: 0,
                  child: IgnorePointer(
                    child: Center(
                      child: Opacity(
                        opacity: progress,
                        child: const DecoratedBox(
                          decoration: BoxDecoration(
                            color: Color(0x23F5F5F7),
                            shape: BoxShape.circle,
                          ),
                          child: SizedBox.square(
                            dimension: 30,
                            child: Icon(
                              Icons.reply_rounded,
                              size: 19,
                              color: Color(0xE6F5F5F7),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              Transform.translate(
                offset: Offset(_direction * distance, 0),
                child: child,
              ),
            ],
          );
        },
      ),
    );
  }
}
