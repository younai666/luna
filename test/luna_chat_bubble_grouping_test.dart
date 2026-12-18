import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_send_motion.dart';

void main() {
  testWidgets(
    'a fast reply shares the launch frame without delaying delivery',
    (tester) async {
      final motion = LunaSendMotion();
      final user = _message('mine', 1000, sender: LunaMessageSender.user);
      final ai = _message('reply', 1100);
      await _pumpFeed(tester, [], motion: motion);
      motion.commit(user.id, const Rect.fromLTWH(120, 450, 200, 52));
      await _pumpFeed(tester, [user, ai], motion: motion);
      expect(_bubble(ai), findsOneWidget);
      double opacity(LunaChatMessage msg) =>
          tester.widget<FadeTransition>(_entrance(msg)).opacity.value;
      await tester.pump(const Duration(milliseconds: 60));
      expect(opacity(user), greaterThan(0));
      expect(opacity(ai), 0);
      await tester.pump(const Duration(milliseconds: 80));
      expect(opacity(ai), greaterThan(0));
      await tester.pumpAndSettle();
      expect(_entrance(ai), findsNothing);
    },
  );

  testWidgets('a recalled emoji keeps its original size while fading out', (
    tester,
  ) async {
    final msg = _message('😂', 1000);
    await _pumpFeed(tester, [msg]);
    await tester.pumpAndSettle();
    final before = tester.getRect(find.text(msg.text));
    await _pumpFeed(tester, [
      msg.copyWith(text: '', recall: (text: msg.text, atMs: 1100)),
    ]);
    expect(tester.getRect(find.text(msg.text)), before);
    await tester.pumpAndSettle();
    expect(find.text(msg.text), findsNothing);
    expect(find.byKey(LunaChatFeed.recalledBubbleKey(msg.id)), findsOneWidget);
  });

  testWidgets('standalone emoji use graphemes and never join text bubbles', (
    tester,
  ) async {
    _useTallView(tester);
    final before = _message('before', 1000);
    final after = _message('after', 2000);
    final singles = [
      _message('👨‍👩‍👧‍👦', 1200, reaction: '👍'),
      _message('👍🏽🇨🇳', 1300),
      _message('❤️#️⃣🥲', 1400, sender: LunaMessageSender.user),
    ];
    final normal = [
      for (final text in ['1', '1️', '❤︎', '去吗😊', '😅😅😅😅'])
        _message(text, 3000),
      LunaChatMessage(
        id: 'quote',
        text: '🎉',
        sender: LunaMessageSender.user,
        replyToMessageId: before.id,
      ),
    ];
    await _pumpFeed(tester, [before, ...singles, after, ...normal]);
    for (final (i, msg) in singles.indexed) {
      expect(tester.widget<Container>(_bubble(msg)).decoration, isNull);
      expect(
        tester.widget<Text>(find.text(msg.text)).style!.fontSize,
        [64, 48, 38][i],
      );
    }
    expect(
      find.byKey(LunaChatFeed.reactionBadgeKey(singles.first.id)),
      findsOneWidget,
    );
    for (final msg in normal) {
      expect(
        tester.widget<Container>(_bubble(msg)).decoration,
        isA<BoxDecoration>(),
        reason: msg.text,
      );
    }
    _expectSide(tester, before, top: 22, bottom: 22);
    expect(_radius(tester, after).topLeft.x, 22);
  });

  testWidgets('group reactions aggregate and clear the next bubble', (
    tester,
  ) async {
    _useTallView(tester);
    final first = _message('第一条', 1000, sender: LunaMessageSender.user);
    final next = _message('第二条', 2000, sender: LunaMessageSender.user);
    await _pumpFeed(tester, [first, next], group: true);
    final originalGap = _gap(tester, first, next);
    await _pumpFeed(tester, [
      first.copyWith(groupReactions: {'lin': '😂', 'yun': '😂', 'yu': '👍'}),
      next,
    ], group: true);
    await tester.pumpAndSettle();
    final badge = find.byKey(LunaChatFeed.reactionBadgeKey(first.id));
    expect(find.text('😂 2  👍'), findsOneWidget);
    final frame = tester.widget<DecoratedBox>(
      find.descendant(
        of: badge,
        matching: find.byWidgetPredicate(
          (widget) =>
              widget is DecoratedBox && widget.decoration is ShapeDecoration,
        ),
      ),
    );
    final decoration = frame.decoration as ShapeDecoration;
    expect(decoration.shape, isA<StadiumBorder>());
    expect(decoration.shadows, isNull);
    expect(
      tester.getBottomLeft(badge).dy,
      lessThan(tester.getTopLeft(_bubble(next)).dy),
    );
    expect(_gap(tester, first, next), greaterThan(originalGap));
    await _pumpFeed(tester, [first, next], group: true);
    await tester.pump(const Duration(milliseconds: 40));
    expect(badge, findsOneWidget);
    expect(
      find.descendant(
        of: find.ancestor(of: badge, matching: find.byType(LunaGlassReveal)),
        matching: find.byType(ClipRect),
      ),
      findsNothing,
    );
    expect(
      tester.getBottomLeft(badge).dy,
      lessThan(tester.getTopLeft(_bubble(next)).dy),
    );
    await tester.pumpAndSettle();
    expect(badge, findsNothing);
    expect(_gap(tester, first, next), closeTo(originalGap, .01));
  });

  testWidgets('adjacent text joins on the sender side and clears badges', (
    tester,
  ) async {
    _useTallView(tester);
    final userFirst = _message(
      'user first',
      0,
      sender: LunaMessageSender.user,
      reaction: '\u2764',
    );
    final userMiddle = _message(
      'user middle',
      0,
      sender: LunaMessageSender.user,
    );
    final userLast = _message(
      'user last',
      2000,
      sender: LunaMessageSender.user,
    );
    final aiFirst = _message('AI first', 3000);
    final aiMiddle = _message('AI middle', 4000);
    final aiLast = _message('AI last', 5000);

    await _pumpFeed(tester, [
      userFirst,
      userMiddle,
      userLast,
      aiFirst,
      aiMiddle,
      aiLast,
    ]);

    for (final (first, middle, last) in [
      (userFirst, userMiddle, userLast),
      (aiFirst, aiMiddle, aiLast),
    ]) {
      _expectSide(tester, first, top: 22.0, bottom: 8.0);
      _expectSide(tester, middle, top: 8.0, bottom: 8.0);
      _expectSide(tester, last, top: 8.0, bottom: 22.0);
      expect(_gap(tester, middle, last), closeTo(4.0, 0.01));
    }
    expect(_gap(tester, userLast, aiFirst), closeTo(14.0, 0.01));
    expect(_gap(tester, userFirst, userMiddle), closeTo(20.0, 0.01));
    final badge = find.byKey(LunaChatFeed.reactionBadgeKey(userFirst.id));
    expect(
      tester.getBottomLeft(badge).dy,
      lessThan(tester.getTopLeft(_bubble(userMiddle)).dy),
    );
  });

  testWidgets('a delayed segment keeps the spacing and corners of its reply', (
    tester,
  ) async {
    _useTallView(tester);
    final first = _message('reply start', 1000, replyGroupId: 'msg_1');
    final resumed = _message('resumed segment', 91000, replyGroupId: 'msg_1');
    final unrelated = _message(
      'independent reply',
      182000,
      replyGroupId: 'msg_4',
    );
    await _pumpFeed(tester, [first, resumed, unrelated]);

    expect(_gap(tester, first, resumed), closeTo(4.0, 0.01));
    _expectSide(tester, first, top: 22.0, bottom: 8.0);
    _expectSide(tester, resumed, top: 8.0, bottom: 22.0);
    expect(_gap(tester, resumed, unrelated), closeTo(14.0, 0.01));
  });

  testWidgets('gap, reversed time, legacy, photos and recalls split groups', (
    tester,
  ) async {
    _useTallView(tester);
    final first = _message('first', 0);
    final exactLimit = _message('exact limit', 60000);
    final late = _message('late', 120001);
    final backwards = _message('backwards', 120000);
    final legacy = _message('legacy', null);
    const sameReply = 'msg_1';
    final beforePhoto = _message(
      'before photo',
      121000,
      replyGroupId: sameReply,
    );
    final photo = _message(
      'photo with text',
      121100,
      replyGroupId: sameReply,
      photos: const [LunaPickedPhoto(path: '', name: 'photo')],
    );
    final beforeRecall = _message(
      'before recall',
      121200,
      replyGroupId: sameReply,
    );
    final recalled = _message(
      'recalled',
      121300,
      replyGroupId: sameReply,
    ).copyWith(text: '', recall: (text: 'original message', atMs: 121350));
    final afterRecall = _message(
      'after recall',
      121400,
      replyGroupId: sameReply,
    );

    await _pumpFeed(tester, [
      first,
      exactLimit,
      late,
      backwards,
      legacy,
      beforePhoto,
      photo,
      beforeRecall,
      recalled,
      afterRecall,
    ]);

    _expectSide(tester, first, top: 22.0, bottom: 8.0);
    _expectSide(tester, exactLimit, top: 8.0, bottom: 22.0);
    for (final message in [
      late,
      backwards,
      legacy,
      beforePhoto,
      beforeRecall,
      afterRecall,
    ]) {
      _expectSide(tester, message, top: 22.0, bottom: 22.0);
    }
    for (final (before, after) in [
      (exactLimit, late),
      (late, backwards),
      (backwards, legacy),
      (legacy, beforePhoto),
      (beforePhoto, photo),
      (photo, beforeRecall),
    ]) {
      expect(_gap(tester, before, after), closeTo(14.0, 0.01));
    }
  });

  testWidgets('append morphs old caps and recall keeps its row identity', (
    tester,
  ) async {
    final first = _message('first', 0);
    final middle = _message('middle', 1000);
    final last = _message('last', 2000);
    await _pumpFeed(tester, [first, middle]);

    final middleRow = find.byKey(ValueKey<String>(middle.id));
    final originalRow = tester.element(middleRow);
    await _pumpFeed(tester, [first, middle, last]);
    expect(tester.element(middleRow), same(originalRow));
    expect(_entrance(middle), findsNothing);
    expect(_entrance(last), findsOneWidget);
    expect(_radius(tester, middle).bottomLeft.x, 22.0);
    await tester.pump(const Duration(milliseconds: 64));
    expect(_radius(tester, middle).bottomLeft.x, inExclusiveRange(8.0, 22.0));
    await tester.pumpAndSettle();
    _expectSide(tester, middle, top: 8.0, bottom: 8.0);

    await tester.longPress(_bubble(middle));
    await tester.pumpAndSettle();
    expect(find.byKey(LunaChatFeed.copyCapsuleKey), findsOneWidget);
    final recalled = middle.copyWith(
      text: '',
      recall: (text: middle.text, atMs: 2500),
    );
    await _pumpFeed(tester, [first, recalled, last]);
    expect(tester.element(middleRow), same(originalRow));
    expect(_entrance(first), findsNothing);
    expect(_entrance(last), findsNothing);
    await tester.pumpAndSettle();
    expect(find.byKey(LunaChatFeed.copyCapsuleKey), findsNothing);
    _expectSide(tester, first, top: 22.0, bottom: 22.0);
    _expectSide(tester, last, top: 22.0, bottom: 22.0);
  });

  testWidgets('reduced motion applies grouped shapes without an entrance', (
    tester,
  ) async {
    final first = _message('first', 0);
    final second = _message('second', 1000);
    await _pumpFeed(tester, [first], reduceMotion: true);
    await _pumpFeed(tester, [first, second], reduceMotion: true);

    _expectSide(tester, first, top: 22.0, bottom: 8.0);
    _expectSide(tester, second, top: 8.0, bottom: 22.0);
    expect(_gap(tester, first, second), closeTo(4.0, 0.01));
    expect(_entrance(second), findsNothing);
  });
}

LunaChatMessage _message(
  String id,
  int? sentAtMs, {
  LunaMessageSender sender = LunaMessageSender.ai,
  String? reaction,
  String? replyGroupId,
  List<LunaPickedPhoto> photos = const [],
}) => LunaChatMessage(
  id: id,
  sender: sender,
  sentAtMs: sentAtMs,
  text: id,
  reactionEmoji: reaction,
  replyGroupId: replyGroupId,
  photos: photos,
);

void _useTallView(WidgetTester tester) {
  tester.view.devicePixelRatio = 1.0;
  tester.view.physicalSize = const Size(480.0, 1200.0);
  addTearDown(tester.view.resetDevicePixelRatio);
  addTearDown(tester.view.resetPhysicalSize);
}

Future<void> _pumpFeed(
  WidgetTester tester,
  List<LunaChatMessage> messages, {
  LunaSendMotion? motion,
  bool reduceMotion = false,
  bool group = false,
}) => tester.pumpWidget(
  MaterialApp(
    builder: (context, child) => MediaQuery(
      data: MediaQuery.of(context).copyWith(disableAnimations: reduceMotion),
      child: child!,
    ),
    home: Scaffold(
      body: LunaChatFeed(
        conversationId: 'grouping',
        sendMotion: motion,
        messages: messages,
        groupSpeakerFor: group
            ? (message) => (name: message.senderName ?? '群友', avatarPath: '')
            : null,
      ),
    ),
  ),
);

Finder _bubble(LunaChatMessage message) => find.byKey(
  message.isUser
      ? LunaChatFeed.userBubbleKey(message.id)
      : LunaChatFeed.aiBubbleKey(message.id),
);

Finder _entrance(LunaChatMessage message) => find.ancestor(
  of: _bubble(message),
  matching: find.byWidgetPredicate(
    (widget) => widget is FadeTransition && widget.child is AnimatedBuilder,
  ),
);

BorderRadius _radius(WidgetTester tester, LunaChatMessage message) {
  final decoration = tester.widget<Container>(_bubble(message)).decoration;
  return (decoration as BoxDecoration).borderRadius! as BorderRadius;
}

void _expectSide(
  WidgetTester tester,
  LunaChatMessage message, {
  required double top,
  required double bottom,
}) {
  final radius = _radius(tester, message);
  expect(
    (
      radius.topLeft.x,
      radius.topRight.x,
      radius.bottomLeft.x,
      radius.bottomRight.x,
    ),
    message.isUser ? (22.0, top, 22.0, bottom) : (top, 22.0, bottom, 22.0),
    reason: message.id,
  );
}

double _gap(WidgetTester tester, LunaChatMessage first, LunaChatMessage next) =>
    tester.getTopLeft(_bubble(next)).dy -
    tester.getBottomLeft(_bubble(first)).dy;
