import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/widgets/luna_chat_feed.dart';

LunaChatMessage _message(String id, DateTime time) => LunaChatMessage(
  id: id,
  sender: LunaMessageSender.user,
  text: id,
  sentAtMs: time.millisecondsSinceEpoch,
);

void main() {
  testWidgets('marks elapsed gaps and calendar days using stored times', (
    tester,
  ) async {
    await tester.binding.setSurfaceSize(const Size(420, 1360));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    await tester.pumpWidget(
      MaterialApp(
        home: LunaChatFeed(
          conversationId: 'dated',
          localNow: () => DateTime(2026, 3, 3, 10),
          messages: [
            const LunaChatMessage(
              id: 'legacy',
              sender: LunaMessageSender.user,
              text: '旧消息',
              localDate: '2024-02-02',
            ),
            _message('first dated', DateTime(2025, 12, 31, 23, 59)),
            _message('older this year', DateTime(2026, 3, 1, 12, 34)),
            _message('just before midnight', DateTime(2026, 3, 2, 23, 59)),
            _message('midnight', DateTime(2026, 3, 3)),
            _message('within the gap', DateTime(2026, 3, 3, 0, 19, 59)),
            _message('at the gap', DateTime(2026, 3, 3, 0, 39, 59)),
            const LunaChatMessage(
              id: 'legacy after dated',
              sender: LunaMessageSender.user,
              text: '时间未知',
            ),
            _message('unverifiable gap', DateTime(2026, 3, 3, 8, 50)),
          ],
        ),
      ),
    );
    await tester.pumpAndSettle();

    double previousY = tester.getCenter(find.text('旧消息')).dy;
    for (final label in [
      '2025年12月31日 23:59',
      '3月1日 12:34',
      '昨天 11:59 下午',
      '今天 12:00 上午',
      '今天 12:39 上午',
    ]) {
      final marker = find.text(label);
      expect(marker, findsOneWidget);
      final center = tester.getCenter(marker);
      expect(center.dx, 210);
      expect(center.dy, greaterThan(previousY));
      previousY = center.dy;
    }
    expect(find.text('今天 12:19 上午'), findsNothing);
    expect(find.text('今天 8:50 上午'), findsNothing);
  });

  testWidgets('refreshes relative dates at midnight and on resume', (
    tester,
  ) async {
    var now = DateTime(2026, 11, 30, 23, 59, 58);
    final message = _message('晚安', DateTime(2026, 11, 30, 20, 50));
    await tester.pumpWidget(
      MaterialApp(
        home: LunaChatFeed(
          conversationId: 'late night',
          localNow: () => now,
          messages: [message],
        ),
      ),
    );
    expect(find.text('今天 8:50 下午'), findsOneWidget);
    final bubble = find.byKey(LunaChatFeed.userBubbleKey(message.id));
    final position = tester.getTopLeft(bubble);
    now = DateTime(2026, 12, 1);
    await tester.pump(const Duration(seconds: 2));
    expect(find.text('昨天 8:50 下午'), findsOneWidget);
    expect(tester.getTopLeft(bubble), position);

    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
    now = DateTime(2026, 12, 2, 7);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    await tester.pump();
    expect(find.text('11月30日 20:50'), findsOneWidget);
    expect(tester.getTopLeft(bubble), position);
  });
}
