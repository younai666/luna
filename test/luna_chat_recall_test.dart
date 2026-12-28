import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/widgets/luna_chat_feed.dart';

void main() {
  testWidgets(
    'a live recall shrinks in place and the original stops being selectable',
    (tester) async {
      final haptics = <String>[];
      final messenger =
          TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
        if (call.method == 'HapticFeedback.vibrate') {
          haptics.add(call.arguments as String);
        }
        return null;
      });
      addTearDown(
        () => messenger.setMockMethodCallHandler(SystemChannels.platform, null),
      );
      final semantics = tester.ensureSemantics();
      final original = List.filled(6, '我差点就把那句话说出来了').join('\n');
      final draft = _ai('draft', original, 1000);
      final recalled = draft.copyWith(
        text: '',
        recall: (text: original, atMs: 2000),
      );
      final correction = _ai('correction', '我是说，路上小心', 2328);
      final row = find.byKey(const ValueKey<String>('draft'));
      final notice = find.byKey(LunaChatFeed.recalledBubbleKey('draft'));

      await _showFeed(tester, [draft], pendingRecall: draft.id);
      final originalElement = tester.element(row);
      final before = tester.getSize(row).height;
      await tester.longPress(find.byKey(LunaChatFeed.aiBubbleKey(draft.id)));
      expect(find.byKey(LunaChatFeed.copyCapsuleKey), findsNothing);
      expect(find.text(correction.text), findsNothing);

      await _showFeed(tester, [recalled]);
      expect(tester.element(row), same(originalElement));
      expect(tester.getSize(row).height, closeTo(before, 1));
      expect(find.bySemanticsLabel(original), findsNothing);
      semantics.dispose();
      await tester.pump(const Duration(milliseconds: 120));
      final during = tester.getSize(row).height;
      expect(during, lessThan(before));
      await tester.pumpAndSettle();
      expect(tester.getSize(row).height, lessThan(during));
      expect(find.text(original), findsNothing);
      expect(notice, findsOneWidget);
      final noticeSize = tester.getSize(notice);
      expect(noticeSize.width, lessThan(128.0));
      expect(noticeSize.height, lessThan(30.0));
      expect(
        tester.getCenter(notice).dx,
        tester.view.physicalSize.width / tester.view.devicePixelRatio / 2,
      );
      expect(haptics, ['HapticFeedbackType.selectionClick']);

      await _showFeed(tester, [recalled, correction]);
      await tester.pumpAndSettle();
      expect(tester.element(row), same(originalElement));
      expect(find.text(correction.text), findsOneWidget);

      await tester.pumpWidget(const SizedBox.shrink());
      await _showFeed(tester, [recalled, correction]);
      expect(find.text(original), findsNothing);
      expect(notice, findsOneWidget);
      expect(haptics, ['HapticFeedbackType.selectionClick']);
    },
  );

  testWidgets('a display-name prefix keeps the recall notice compact', (
    tester,
  ) async {
    final semantics = tester.ensureSemantics();
    tester.view.physicalSize = const Size(320, 680);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    final recalled = _ai(
      'recalled',
      '',
      1000,
    ).copyWith(recall: (text: '原消息', atMs: 2000));
    final notice = find.byKey(LunaChatFeed.recalledBubbleKey(recalled.id));

    await _showFeed(tester, [recalled]);
    expect(find.text('撤回了一条消息'), findsOneWidget);
    final originalHeight = tester.getSize(notice).height;
    final action = find.text('撤回了一条消息');
    final actionWidth = tester.getSize(action).width;

    await _showFeed(tester, [recalled], characterDisplayName: ' 小月亮 ');
    expect(find.bySemanticsLabel('小月亮撤回了一条消息'), findsOneWidget);
    expect(tester.getSize(notice).height, originalHeight);
    expect(
      tester.getCenter(notice).dx,
      tester.view.physicalSize.width / tester.view.devicePixelRatio / 2,
    );

    final longName = '长备注' * 9;
    await _showFeed(tester, [recalled], characterDisplayName: longName);
    expect(find.bySemanticsLabel('$longName撤回了一条消息'), findsOneWidget);
    expect(tester.getSize(action).width, actionWidth);
    expect(tester.getSize(notice).height, originalHeight);
    expect(tester.getSize(notice).width, lessThan(320.0));
    semantics.dispose();
  });

  testWidgets('a correction does not pull a reader back to the bottom', (
    tester,
  ) async {
    final history = List<LunaChatMessage>.generate(
      80,
      (i) => _ai('m$i', '历史消息 $i', i * 2000),
    );
    final draft = history.last;
    await _showFeed(tester, history, pendingRecall: draft.id);
    await tester.pumpAndSettle();
    final scrollable = tester.state<ScrollableState>(
      find.byType(Scrollable).first,
    );
    scrollable.position.jumpTo(280);
    await tester.pumpAndSettle();
    expect(scrollable.position.pixels, closeTo(280, 0.1));
    addTearDown(tester.view.resetViewInsets);
    tester.view.viewInsets = FakeViewPadding(
      bottom: 220 * tester.view.devicePixelRatio,
    );
    await tester.pumpAndSettle();
    expect(scrollable.position.pixels, closeTo(280, 0.1));
    await _showFeed(tester, [
      ...history.take(history.length - 1),
      draft.copyWith(text: '', recall: (text: draft.text, atMs: 161000)),
      _ai('correction', '改口后的消息', 161328),
    ]);
    await tester.pumpAndSettle();
    expect(scrollable.position.pixels, closeTo(280, 0.1));
    expect(tester.takeException(), isNull);
  });

  testWidgets('zero-size stickers render with finite dimensions', (
    tester,
  ) async {
    const zeroSticker = LunaStickerAttachment(
      filePath: '/tmp/nonexistent-zero-sticker.png',
      thumbPath: '/tmp/nonexistent-zero-sticker.png',
      mimeType: 'image/png',
      isAnimated: false,
      width: 0,
      height: 0,
    );
    const halfZero = LunaStickerAttachment(
      filePath: '/tmp/nonexistent-half-zero-sticker.png',
      thumbPath: '/tmp/nonexistent-half-zero-sticker.png',
      mimeType: 'image/png',
      isAnimated: false,
      width: 0,
      height: 80,
    );
    final first = LunaChatMessage(
      id: 'stk0',
      text: '',
      sender: LunaMessageSender.ai,
      sticker: zeroSticker,
      sentAtMs: 1000,
    );
    final second = LunaChatMessage(
      id: 'stk1',
      text: '',
      sender: LunaMessageSender.ai,
      sticker: halfZero,
      sentAtMs: 2000,
    );
    await _showFeed(tester, [first, second]);
    await tester.pump();
    expect(tester.takeException(), isNull);
    final firstSize = tester.getSize(
      find.byKey(const ValueKey<String>('stk0')),
    );
    final secondSize = tester.getSize(
      find.byKey(const ValueKey<String>('stk1')),
    );
    expect(firstSize.width.isFinite && firstSize.height.isFinite, isTrue);
    expect(secondSize.width.isFinite && secondSize.height.isFinite, isTrue);
    expect(firstSize.height, greaterThan(40));
    expect(secondSize.height, greaterThan(40));
  });

  testWidgets('recalled sticker shrinks from media bounds instead of empty text', (
    tester,
  ) async {
    const sticker = LunaStickerAttachment(
      filePath: '/tmp/nonexistent-recall-sticker.png',
      thumbPath: '/tmp/nonexistent-recall-sticker.png',
      mimeType: 'image/png',
      isAnimated: false,
      width: 120,
      height: 120,
    );
    final draft = LunaChatMessage(
      id: 'media_draft',
      text: '',
      sender: LunaMessageSender.ai,
      sticker: sticker,
      sentAtMs: 1000,
    );
    final recalled = LunaChatMessage(
      id: 'media_draft',
      text: '',
      sender: LunaMessageSender.ai,
      sentAtMs: 1000,
      recall: (text: '', atMs: 2000),
    );
    final row = find.byKey(const ValueKey<String>('media_draft'));
    await _showFeed(tester, [draft], pendingRecall: draft.id);
    await tester.pump();
    final before = tester.getSize(row).height;
    expect(before, greaterThan(100));
    await _showFeed(tester, [recalled]);
    await tester.pump(const Duration(milliseconds: 60));
    final during = tester.getSize(row).height;
    expect(during, greaterThan(40));
    await tester.pumpAndSettle();
    expect(tester.getSize(row).height, lessThan(before));
    expect(tester.takeException(), isNull);
  });

  testWidgets('recalled pure photo shrinks from media bounds instead of empty text', (
    tester,
  ) async {
    final draft = LunaChatMessage(
      id: 'photo_draft',
      text: '',
      sender: LunaMessageSender.ai,
      photos: const [LunaPickedPhoto(path: '/tmp/nonexistent-recall-photo.jpg', name: 'p.jpg')],
      sentAtMs: 1000,
    );
    final recalled = LunaChatMessage(
      id: 'photo_draft',
      text: '',
      sender: LunaMessageSender.ai,
      sentAtMs: 1000,
      recall: (text: '', atMs: 2000),
    );
    final row = find.byKey(const ValueKey<String>('photo_draft'));
    await _showFeed(tester, [draft], pendingRecall: draft.id);
    await tester.pump();
    final before = tester.getSize(row).height;
    expect(before, greaterThan(100));
    await _showFeed(tester, [recalled]);
    await tester.pump(const Duration(milliseconds: 60));
    final during = tester.getSize(row).height;
    expect(during.isFinite && during > 40, isTrue);
    await tester.pumpAndSettle();
    expect(tester.getSize(row).height, lessThan(before));
    expect(find.byKey(LunaChatFeed.recalledBubbleKey('photo_draft')), findsOneWidget);
    expect(tester.takeException(), isNull);
  });
}

LunaChatMessage _ai(String id, String text, int sentAtMs) => LunaChatMessage(
  id: id,
  text: text,
  sender: LunaMessageSender.ai,
  sentAtMs: sentAtMs,
);

Future<void> _showFeed(
  WidgetTester tester,
  List<LunaChatMessage> messages, {
  String? pendingRecall,
  String characterDisplayName = '',
}) => tester.pumpWidget(
  MaterialApp(
    home: LunaChatFeed(
      conversationId: 'recall',
      messages: messages,
      pendingRecallMessageId: pendingRecall,
      characterDisplayName: characterDisplayName,
    ),
  ),
);
