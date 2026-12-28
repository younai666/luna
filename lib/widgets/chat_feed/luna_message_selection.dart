part of '../luna_chat_feed.dart';

/// Highlights the selected text in place and shows draggable handles and a
/// Liquid Glass action capsule above the chat.
class _AiInlineSelectableText extends StatefulWidget {
  const _AiInlineSelectableText({
    super.key,
    required this.text,
    required this.style,
    required this.initialSelection,
    required this.maxWidth,
    this.lockedWidth,
    this.onDismiss,
    this.onReply,
  });

  final String text;
  final TextStyle style;
  final TextSelection initialSelection;
  final double maxWidth;
  final double? lockedWidth;
  final VoidCallback? onDismiss;
  final VoidCallback? onReply;

  @override
  State<_AiInlineSelectableText> createState() =>
      _AiInlineSelectableTextState();
}

class _AiInlineSelectableTextState extends State<_AiInlineSelectableText> {
  final GlobalKey _textKey = GlobalKey();
  final OverlayPortalController _selectionPortal = OverlayPortalController();
  late int _start;
  late int _end;
  bool _dismissed = false;

  // Cached local selection highlight rectangles for instant repaint.
  List<Rect> _highlightRects = const <Rect>[];
  Offset? _startHandleGlobal;
  Offset? _endHandleGlobal;
  Offset? _capsuleAnchorGlobal;

  @override
  void initState() {
    super.initState();
    final int len = widget.text.length;
    if (len == 0) {
      _start = 0;
      _end = 0;
    } else if (widget.initialSelection.isValid &&
        !widget.initialSelection.isCollapsed) {
      _start = widget.initialSelection.start.clamp(0, len - 1);
      _end = widget.initialSelection.end.clamp(_start + 1, len);
    } else {
      _start = 0;
      _end = len;
    }

    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || _dismissed) return;
      _recomputeSelectionGeometry();
      _selectionPortal.show();
    });
  }

  RenderParagraph? get _textParagraph {
    final RenderObject? renderObject = _textKey.currentContext
        ?.findRenderObject();
    return renderObject is RenderParagraph &&
            renderObject.hasSize &&
            renderObject.size.width > 0.5
        ? renderObject
        : null;
  }

  void _recomputeSelectionGeometry() {
    final RenderParagraph? box = _textParagraph;
    if (box == null) return;

    final TextSelection sel = TextSelection(
      baseOffset: _start,
      extentOffset: _end,
    );
    final List<ui.TextBox> boxes = box.getBoxesForSelection(sel);
    final List<Rect> rects = boxes
        .map((ui.TextBox b) => b.toRect())
        .toList(growable: false);

    Offset? startGlobal;
    Offset? endGlobal;
    Offset? anchorGlobal;
    if (boxes.isNotEmpty) {
      final ui.TextBox first = boxes.first;
      final ui.TextBox last = boxes.last;
      startGlobal = box.localToGlobal(Offset(first.left, first.bottom));
      endGlobal = box.localToGlobal(Offset(last.right, last.bottom));

      double minLeft = first.left;
      double maxRight = first.right;
      final double topY = first.top;
      for (final ui.TextBox b in boxes) {
        if ((b.top - topY).abs() <= 4.0) {
          minLeft = math.min(minLeft, b.left);
          maxRight = math.max(maxRight, b.right);
        }
      }
      anchorGlobal = box.localToGlobal(
        Offset((minLeft + maxRight) * 0.5, topY),
      );
    } else {
      anchorGlobal = box.localToGlobal(Offset(box.size.width * 0.5, 0.0));
    }

    setState(() {
      _highlightRects = rects;
      _startHandleGlobal = startGlobal;
      _endHandleGlobal = endGlobal;
      _capsuleAnchorGlobal = anchorGlobal;
    });
  }

  Widget _buildSelectionOverlay(Color accent) {
    final Offset? anchor = _capsuleAnchorGlobal;
    final Offset? startPos = _startHandleGlobal;
    final Offset? endPos = _endHandleGlobal;

    return Stack(
      children: <Widget>[
        Positioned.fill(
          child: GestureDetector(
            behavior: HitTestBehavior.translucent,
            onTap: _dismiss,
          ),
        ),
        if (startPos != null)
          _LiquidSelectionHandle(
            key: LunaChatFeed.selectionStartHandleKey,
            anchor: startPos,
            isStart: true,
            accentColor: accent,
            onDragUpdate: (Offset globalPos) =>
                _handleDrag(isStart: true, globalPos: globalPos),
          ),
        if (endPos != null)
          _LiquidSelectionHandle(
            key: LunaChatFeed.selectionEndHandleKey,
            anchor: endPos,
            isStart: false,
            accentColor: accent,
            onDragUpdate: (Offset globalPos) =>
                _handleDrag(isStart: false, globalPos: globalPos),
          ),
        if (anchor != null)
          LunaActionCapsule(
            anchor: anchor,
            actions: [
              (
                label: '复制',
                key: LunaChatFeed.copyCapsuleKey,
                onTap: _copySelected,
              ),
              (
                label: '全选',
                key: LunaChatFeed.selectAllCapsuleKey,
                onTap: _selectAll,
              ),
              if (widget.onReply case final reply?)
                (
                  label: '引用',
                  key: LunaChatFeed.replyCapsuleKey,
                  onTap: () {
                    _dismiss();
                    reply();
                  },
                ),
            ],
          ),
      ],
    );
  }

  void _handleDrag({required bool isStart, required Offset globalPos}) {
    if (_dismissed || !mounted || widget.text.isEmpty) return;
    final RenderParagraph? box = _textParagraph;
    if (box == null) return;

    // Offset slightly upward from the teardrop bulb center straight into the
    // middle of the target text line for magnetic finger tracking.
    final Offset local = box.globalToLocal(globalPos) - const Offset(0.0, 14.0);
    final Offset clampedLocal = Offset(
      local.dx.clamp(0.0, box.size.width),
      local.dy.clamp(0.0, math.max(0.0, box.size.height - 1.0)),
    );
    final int offset = box
        .getPositionForOffset(clampedLocal)
        .offset
        .clamp(0, widget.text.length);

    final text = widget.text;
    int nextStart = _start;
    int nextEnd = _end;
    if (isStart) {
      if (offset < nextEnd) {
        nextStart = offset;
      } else if (offset > nextEnd) {
        nextStart = nextEnd;
        nextEnd = offset;
      } else {
        nextStart = _stepBack(text, nextEnd);
      }
    } else {
      if (offset > nextStart) {
        nextEnd = offset;
      } else if (offset < nextStart) {
        nextEnd = nextStart;
        nextStart = offset;
      } else {
        nextEnd = _stepForward(text, nextStart);
      }
    }

    if (nextStart == nextEnd) {
      if (nextEnd < text.length) {
        nextEnd = _stepForward(text, nextStart);
      } else if (nextStart > 0) {
        nextStart = _stepBack(text, nextEnd);
      }
    }
    nextStart = _snapBoundary(text, nextStart, forward: false);
    nextEnd = _snapBoundary(text, nextEnd, forward: true);

    if (nextStart != _start || nextEnd != _end) {
      _start = nextStart;
      _end = nextEnd;
      HapticFeedback.selectionClick();
      _recomputeSelectionGeometry();
    }
  }

  static bool _isHighSurrogate(int unit) => unit >= 0xD800 && unit <= 0xDBFF;
  static bool _isLowSurrogate(int unit) => unit >= 0xDC00 && unit <= 0xDFFF;

  static int _snapBoundary(String text, int offset, {required bool forward}) {
    final clamped = offset.clamp(0, text.length);
    if (clamped > 0 &&
        clamped < text.length &&
        _isHighSurrogate(text.codeUnitAt(clamped - 1)) &&
        _isLowSurrogate(text.codeUnitAt(clamped))) {
      return forward ? clamped + 1 : clamped - 1;
    }
    return clamped;
  }

  static int _stepBack(String text, int offset) {
    final pos = offset.clamp(0, text.length);
    if (pos == 0) return 0;
    if (pos >= 2 &&
        _isLowSurrogate(text.codeUnitAt(pos - 1)) &&
        _isHighSurrogate(text.codeUnitAt(pos - 2))) {
      return pos - 2;
    }
    return pos - 1;
  }

  static int _stepForward(String text, int offset) {
    final pos = offset.clamp(0, text.length);
    if (pos >= text.length) return text.length;
    if (pos + 1 < text.length &&
        _isHighSurrogate(text.codeUnitAt(pos)) &&
        _isLowSurrogate(text.codeUnitAt(pos + 1))) {
      return pos + 2;
    }
    return pos + 1;
  }

  void _selectAll() {
    if (_dismissed || widget.text.isEmpty) return;
    if (_start != 0 || _end != widget.text.length) {
      _start = 0;
      _end = widget.text.length;
      HapticFeedback.selectionClick();
      _recomputeSelectionGeometry();
    } else {
      HapticFeedback.selectionClick();
    }
  }

  void _dismiss() {
    if (!mounted || _dismissed) return;
    _dismissed = true;
    _selectionPortal.hide();
    widget.onDismiss?.call();
  }

  Future<void> _copySelected() async {
    final String raw = widget.text;
    final int safeStart = _snapBoundary(raw, _start, forward: false);
    final int safeEnd = _snapBoundary(raw, _end, forward: true);
    final String picked = (raw.isNotEmpty && safeStart < safeEnd)
        ? raw.substring(safeStart, safeEnd)
        : raw;
    await Clipboard.setData(ClipboardData(text: picked));
    HapticFeedback.lightImpact();
    _dismiss();
  }

  @override
  Widget build(BuildContext context) {
    final LunaResolvedTheme resolved = LunaThemeScope.of(context);
    final Color accent = LunaColors.accentOnFill(
      resolved.accentColor,
      resolved.aiBubbleColor,
    );
    // The overlay needs the chat's backdrop style for both the glass and text.
    return OverlayPortal(
      controller: _selectionPortal,
      overlayChildBuilder: (_) => _buildSelectionOverlay(accent),
      child: CustomPaint(
        painter: _SelectionHighlightPainter(
          rects: _highlightRects,
          color: accent.withValues(alpha: 0.34),
        ),
        child: Text(
          widget.text,
          key: _textKey,
          textWidthBasis: TextWidthBasis.longestLine,
          style: widget.style,
        ),
      ),
    );
  }
}

class _SelectionHighlightPainter extends CustomPainter {
  const _SelectionHighlightPainter({required this.rects, required this.color});

  final List<Rect> rects;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    if (rects.isEmpty) return;
    final Paint paint = Paint()
      ..color = color
      ..isAntiAlias = true;
    for (final Rect r in rects) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(r.inflate(1.2), const Radius.circular(4.0)),
        paint,
      );
    }
  }

  @override
  bool shouldRepaint(covariant _SelectionHighlightPainter oldDelegate) =>
      oldDelegate.color != color || !listEquals(oldDelegate.rects, rects);
}

/// Smooth draggable teardrop range handle anchored at the start or end of
/// the active AI bubble selection.
class _LiquidSelectionHandle extends StatelessWidget {
  const _LiquidSelectionHandle({
    super.key,
    required this.anchor,
    required this.isStart,
    required this.accentColor,
    required this.onDragUpdate,
  });

  final Offset anchor;
  final bool isStart;
  final Color accentColor;
  final ValueChanged<Offset> onDragUpdate;

  static const double _hitSize = 44.0;

  @override
  Widget build(BuildContext context) {
    // Tip sits right at `anchor`; teardrop bulb hangs cleanly below-left (start)
    // or below-right (end) with generous 44x44dp touch area for effortless drag.
    final double left = isStart
        ? anchor.dx - _hitSize * 0.62
        : anchor.dx - _hitSize * 0.38;
    final double top = anchor.dy - 6.0;

    return Positioned(
      left: left,
      top: top,
      width: _hitSize,
      height: _hitSize,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onPanStart: (DragStartDetails d) => onDragUpdate(d.globalPosition),
        onPanUpdate: (DragUpdateDetails d) => onDragUpdate(d.globalPosition),
        child: CustomPaint(
          painter: _TeardropHandlePainter(isStart: isStart, color: accentColor),
        ),
      ),
    );
  }
}

class _TeardropHandlePainter extends CustomPainter {
  const _TeardropHandlePainter({required this.isStart, required this.color});

  final bool isStart;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final double r = 8.2;
    final Offset center = Offset(
      isStart ? size.width * 0.44 : size.width * 0.56,
      15.5,
    );

    // Classic pointed teardrop pointing toward the exact selection boundary.
    final Path path = Path();
    if (isStart) {
      final Offset tip = Offset(center.dx + r * 0.92, center.dy - r * 0.92);
      path
        ..addOval(Rect.fromCircle(center: center, radius: r))
        ..moveTo(center.dx, center.dy - r)
        ..lineTo(tip.dx, tip.dy)
        ..lineTo(center.dx + r, center.dy)
        ..close();
    } else {
      final Offset tip = Offset(center.dx - r * 0.92, center.dy - r * 0.92);
      path
        ..addOval(Rect.fromCircle(center: center, radius: r))
        ..moveTo(center.dx, center.dy - r)
        ..lineTo(tip.dx, tip.dy)
        ..lineTo(center.dx - r, center.dy)
        ..close();
    }

    canvas.drawShadow(path, const Color(0xCC000000), 4.0, true);
    canvas.drawPath(
      path,
      Paint()
        ..color = color
        ..isAntiAlias = true,
    );
    // Subtle crisp glass rim highlight so the handle pops cleanly on OLED dark.
    canvas.drawCircle(
      Offset(center.dx - 1.8, center.dy - 1.6),
      2.3,
      Paint()
        ..color = const Color(0x55FFFFFF)
        ..isAntiAlias = true,
    );
  }

  @override
  bool shouldRepaint(covariant _TeardropHandlePainter oldDelegate) =>
      oldDelegate.color != color || oldDelegate.isStart != isStart;
}
