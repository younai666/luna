part of '../luna_chat_feed.dart';

class _GroupAvatarGesture extends StatefulWidget {
  const _GroupAvatarGesture({
    super.key,
    required this.label,
    required this.actions,
    required this.child,
  });

  final String label;
  final LunaGroupAvatarActions actions;
  final Widget child;

  @override
  State<_GroupAvatarGesture> createState() => _GroupAvatarGestureState();
}

class _GroupAvatarGestureState extends State<_GroupAvatarGesture>
    with SingleTickerProviderStateMixin {
  late final AnimationController _jelly = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 410),
  );

  void _pat() {
    if (widget.actions.onPat?.call() != true) return;
    HapticFeedback.selectionClick();
    if (!MediaQuery.disableAnimationsOf(context)) _jelly.forward(from: 0);
  }

  @override
  void dispose() {
    _jelly.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Semantics(
    container: true,
    label: widget.label,
    button: true,
    onTap: widget.actions.onOpen,
    onLongPress: widget.actions.onMention,
    excludeSemantics: true,
    child: LunaElasticPress(
      pressedScale: .9,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: widget.actions.onOpen,
        onLongPress: widget.actions.onMention,
        onDoubleTap: widget.actions.onPat == null ? null : _pat,
        child: AnimatedBuilder(
          animation: _jelly,
          child: widget.child,
          builder: (context, child) {
            final t = _jelly.value;
            final ripple = math.sin(t * math.pi * 6) * math.pow(1 - t, 2);
            return Transform.rotate(
              angle: ripple * .19,
              child: Transform.scale(
                scaleX: 1 + ripple * .10,
                scaleY: 1 - ripple * .08,
                child: child,
              ),
            );
          },
        ),
      ),
    ),
  );
}

class _GroupReactionRoster extends StatelessWidget {
  const _GroupReactionRoster({
    required this.message,
    required this.nameFor,
    required this.child,
  });

  final LunaChatMessage message;
  final String Function(String) nameFor;
  final Widget child;

  @override
  Widget build(BuildContext context) => Semantics(
    container: true,
    button: true,
    child: GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: () {
        final box = context.findRenderObject()! as RenderBox;
        final groups = <String, List<String>>{};
        for (final entry in message.groupReactions.entries) {
          groups.putIfAbsent(entry.value, () => []).add(nameFor(entry.key));
        }
        showLunaGlassPopup<void>(
          context,
          anchorAbove: box.localToGlobal(Offset.zero) & box.size,
          alignAnchorRight: message.isUser,
          requestFocus: false,
          builder: (context) {
            final ink = LunaBackdropStyle.glassForegroundOf(context);
            final prism.ColorScheme scheme = prism.Theme.of(
              context,
            ).colorScheme;
            return LunaSurface(
              key: const Key('luna_group_reaction_roster'),
              level: prism.SurfaceLevel.floatingOf(scheme),
              overlayStyle: LiquidGlassOverlayStyle.frosted,
              borderRadius: 18,
              borderSide: LunaSurface.floatingBorderSideOf(
                context,
                alwaysOnPureBlack: true,
              ),
              shadows: LunaSurface.floatingShadowsOf(context, prominent: true),
              padding: const EdgeInsets.symmetric(horizontal: 13, vertical: 9),
              child: SingleChildScrollView(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  spacing: 4,
                  children: [
                    for (final entry in groups.entries)
                      Text(
                        '${entry.key} ${entry.value.join('、')}',
                        style: TextStyle(
                          color: ink,
                          fontSize: 13,
                          height: 1.35,
                        ),
                      ),
                  ],
                ),
              ),
            );
          },
        );
      },
      child: child,
    ),
  );
}

List<InlineSpan> _mentionSpans(
  String text,
  List<LunaMentionRange> ranges,
  Color accent,
) {
  final spans = <InlineSpan>[];
  var cursor = 0;
  for (final range in ranges) {
    if (range.start > cursor) {
      spans.add(TextSpan(text: text.substring(cursor, range.start)));
    }
    spans.add(
      TextSpan(
        text: text.substring(range.start, range.end),
        style: TextStyle(color: accent, fontWeight: FontWeight.w600),
      ),
    );
    cursor = range.end;
  }
  if (cursor < text.length) spans.add(TextSpan(text: text.substring(cursor)));
  return spans;
}
