import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/widgets/luna_typing_indicator.dart';

void main() {
  testWidgets('Typing highlights sweep in place and stop when appropriate', (
    WidgetTester tester,
  ) async {
    Future<void> show({
      bool active = true,
      bool tickersEnabled = true,
      bool reduceMotion = false,
    }) => tester.pumpWidget(
      Directionality(
        textDirection: TextDirection.ltr,
        child: MediaQuery(
          data: MediaQueryData(disableAnimations: reduceMotion),
          child: TickerMode(
            enabled: tickersEnabled,
            child: Center(child: LunaTypingIndicator(active: active)),
          ),
        ),
      ),
    );

    final indicator = find.byType(LunaTypingIndicator);
    final paint = find.descendant(
      of: indicator,
      matching: find.byType(CustomPaint),
    );
    CustomPainter painter() => tester.widget<CustomPaint>(paint).painter!;

    List<({RRect shape, Color color})> highlights() {
      final canvas = TestRecordingCanvas();
      painter().paint(canvas, tester.getSize(paint));
      return canvas.invocations.map((record) {
        final call = record.invocation;
        expect(call.memberName, #drawRRect);
        return (
          shape: call.positionalArguments[0] as RRect,
          color: (call.positionalArguments[1] as Paint).color,
        );
      }).toList();
    }

    await show();
    final footprint = tester.getRect(indicator);
    final runningPainter = painter();
    expect(tester.getSize(indicator), const Size(19, 4.2));
    expect(tester.hasRunningAnimations, isTrue);

    await tester.pump(const Duration(milliseconds: 300));
    for (int leading = 0; leading < 3; leading++) {
      final marks = highlights();
      expect(marks, hasLength(3));
      for (int index = 0; index < marks.length; index++) {
        final center = marks[index].shape.outerRect.center;
        expect(center.dx, closeTo(3.5 + 6 * index, 0.001));
        expect(center.dy, closeTo(2.1, 0.001));
      }
      expect(marks.indexWhere((mark) => mark.color.a > 0.70), leading);
      expect(tester.getRect(indicator), footprint);
      expect(painter(), same(runningPainter));
      await tester.pump(const Duration(milliseconds: 167));
    }

    await show(active: false);
    final outgoing = highlights();
    expect(tester.hasRunningAnimations, isFalse);
    await tester.pump(const Duration(milliseconds: 500));
    expect(highlights(), outgoing);

    await show(tickersEnabled: false);
    expect(tester.hasRunningAnimations, isFalse);
    await show();
    expect(tester.hasRunningAnimations, isTrue);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
    expect(tester.hasRunningAnimations, isFalse);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    expect(tester.hasRunningAnimations, isTrue);

    await show(reduceMotion: true);
    final still = highlights();
    expect(still.map((mark) => mark.color).toSet(), hasLength(1));
    expect(tester.hasRunningAnimations, isFalse);
    await tester.pump(const Duration(seconds: 2));
    expect(highlights(), still);
    expect(tester.getRect(indicator), footprint);
  });
}
