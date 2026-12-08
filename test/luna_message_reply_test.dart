import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_photo_actions.dart';

const _source = LunaChatMessage(
  id: 'source',
  sender: LunaMessageSender.ai,
  text: '等雨停，再一起走。',
);

void main() {
  testWidgets('swipe and the liquid menu quote without interrupting typing', (
    tester,
  ) async {
    final focus = FocusNode();
    final controller = TextEditingController(text: '半句草稿');
    addTearDown(focus.dispose);
    addTearDown(controller.dispose);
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
    LunaChatMessage? quote;
    LunaOutgoingMessage? sent;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: StatefulBuilder(
            builder: (context, update) {
              return Stack(
                children: [
                  Positioned.fill(
                    child: LunaChatFeed(
                      conversationId: 'chat',
                      messages: const [_source],
                      onReply: (id) {
                        expect(id, _source.id);
                        update(() => quote = _source);
                        focus.requestFocus();
                      },
                    ),
                  ),
                  Align(
                    alignment: Alignment.bottomCenter,
                    child: LiquidGlassInputBar(
                      focusNode: focus,
                      controller: controller,
                      replySource: quote,
                      onCancelReply: () => update(() => quote = null),
                      onSend: (message) {
                        sent = message;
                        update(() => quote = null);
                      },
                    ),
                  ),
                ],
              );
            },
          ),
        ),
      ),
    );
    final source = find.byKey(LunaChatFeed.aiBubbleKey(_source.id));
    final preview = find.byKey(LiquidGlassInputBar.replyPreviewKey);
    await tester.timedDrag(
      source,
      const Offset(-92, 0),
      const Duration(milliseconds: 170),
    );
    await tester.pumpAndSettle();
    expect(preview, findsOneWidget);
    expect(haptics, ['HapticFeedbackType.selectionClick']);
    expect(focus.hasFocus, isTrue);
    expect(controller.text, '半句草稿');

    await tester.tap(find.byKey(LiquidGlassInputBar.cancelReplyKey));
    await tester.pumpAndSettle();
    expect(preview, findsNothing);
    expect(focus.hasFocus, isTrue);
    expect(controller.text, '半句草稿');

    await tester.longPress(source);
    await tester.pumpAndSettle();
    expect(find.byKey(LunaChatFeed.copyCapsuleKey), findsOneWidget);
    await tester.tap(find.byKey(LunaChatFeed.replyCapsuleKey));
    await tester.pumpAndSettle();
    expect(preview, findsOneWidget);
    await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
    await tester.pumpAndSettle();
    expect(sent?.replyToMessageId, _source.id);
    expect(sent?.text, '半句草稿');
    expect(preview, findsNothing);
    expect(tester.takeException(), isNull);
  });

  testWidgets('left swipe quotes either sender from empty row space', (
    tester,
  ) async {
    final quoted = <String>[];
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: LunaChatFeed(
            conversationId: 'chat',
            messages: const [
              LunaChatMessage(
                id: 'ai',
                sender: LunaMessageSender.ai,
                text: '嗯',
              ),
              LunaChatMessage(
                id: 'user',
                sender: LunaMessageSender.user,
                text: '好',
              ),
            ],
            onReply: quoted.add,
          ),
        ),
      ),
    );
    final ai = find.byKey(LunaChatFeed.aiBubbleKey('ai'));
    final user = find.byKey(LunaChatFeed.userBubbleKey('user'));
    final original = tester.getRect(ai);
    final blank = original.centerRight + const Offset(120, 0);
    await tester.dragFrom(blank, const Offset(80, 0));
    await tester.pumpAndSettle();
    expect(quoted, isEmpty);
    final gesture = await tester.startGesture(blank);
    await gesture.moveBy(const Offset(-100, 0));
    await tester.pump();
    expect(tester.getTopLeft(ai).dx, inExclusiveRange(0, original.left));
    await gesture.up();
    await tester.pumpAndSettle();
    expect(tester.getRect(ai), original);
    await tester.drag(user, const Offset(-90, 0));
    await tester.pumpAndSettle();
    expect(quoted, ['ai', 'user']);
  });

  for (final group in [false, true]) {
    testWidgets(
      '${group ? 'a group member' : 'an AI'} quote jumps to its distant source',
      (tester) async {
        final start = DateTime(2026, 11, 5, 11);
        int sentAt(int i) => start
            .add(Duration(minutes: (i ~/ 11) * 22, seconds: 8 * (i % 11)))
            .millisecondsSinceEpoch;
        final history = [
          for (int i = 0; i < 100; i++)
            if (i == 33)
              LunaChatMessage(
                id: 'quoted-source',
                text: '周末去哪里？',
                sender: group ? LunaMessageSender.ai : LunaMessageSender.user,
                senderCardId: group ? 'lin' : null,
                senderName: group ? '林晚' : null,
                sentAtMs: sentAt(i),
              )
            else
              LunaChatMessage(
                id: 'history-$i',
                sender: i.isEven
                    ? LunaMessageSender.ai
                    : LunaMessageSender.user,
                text: List.filled(
                  i < 60 ? i % 12 + 1 : 1,
                  '历史消息 $i',
                ).join('\n'),
                sentAtMs: sentAt(i),
              ),
          LunaChatMessage(
            id: 'reply',
            sender: LunaMessageSender.ai,
            senderCardId: group ? 'yun' : null,
            senderName: group ? '云' : null,
            text: '记得带伞。',
            replyToMessageId: 'quoted-source',
          ),
        ];
        await tester.pumpWidget(
          MaterialApp(
            home: LunaChatFeed(
              conversationId: 'chat',
              messages: history,
              groupSpeakerFor: group
                  ? (message) =>
                        (name: message.senderName ?? '群友', avatarPath: '')
                  : null,
            ),
          ),
        );
        final link = find.byKey(LunaChatFeed.replyLinkKey('reply'));
        await tester.scrollUntilVisible(link, 335, maxScrolls: 60);
        await tester.pumpAndSettle();
        final sourceKey = group
            ? LunaChatFeed.aiBubbleKey('quoted-source')
            : LunaChatFeed.userBubbleKey('quoted-source');
        expect(find.byKey(sourceKey), findsNothing);
        if (group) expect(find.text('林晚: 周末去哪里？'), findsOneWidget);
        await tester.tap(link);
        final highlight = find.byKey(
          LunaChatFeed.replyHighlightKey('quoted-source'),
        );
        for (int i = 0; i < 22 && highlight.evaluate().isEmpty; i++) {
          await tester.pump(const Duration(milliseconds: 30));
        }
        expect(highlight, findsOneWidget);
        expect(tester.getCenter(highlight).dy, inInclusiveRange(100, 540));
        await tester.pump(const Duration(milliseconds: 850));
        expect(highlight, findsNothing);
        expect(tester.takeException(), isNull);
      },
    );
  }

  testWidgets('photo context menu keeps Save and quotes a mini preview', (
    tester,
  ) async {
    const photo = LunaChatMessage(
      id: 'image',
      sender: LunaMessageSender.ai,
      photos: [LunaPickedPhoto(path: 'test-image.png', name: 'test-image.png')],
    );
    String? quoted;
    await tester.pumpWidget(
      MaterialApp(
        home: LunaChatFeed(
          conversationId: 'chat',
          messages: const [photo],
          onReply: (id) => quoted = id,
        ),
      ),
    );
    await tester.longPress(find.byType(LunaPhotoActions));
    await tester.pumpAndSettle();
    expect(find.text('保存'), findsOneWidget);
    await tester.tap(find.text('引用'));
    await tester.pumpAndSettle();
    expect(quoted, photo.id);

    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(
          body: Align(
            alignment: Alignment.bottomCenter,
            child: LiquidGlassInputBar(replySource: photo),
          ),
        ),
      ),
    );
    final thumbnail = find.descendant(
      of: find.byKey(LiquidGlassInputBar.replyPreviewKey),
      matching: find.byType(LunaCoverFileImage),
    );
    expect(
      tester.widget<LunaCoverFileImage>(thumbnail).path,
      photo.photos.single.path,
    );
    expect(tester.getSize(thumbnail).width, 26);
  });

  testWidgets(
    'a recalled or missing source is reduced to a status in the bubble',
    (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          home: LunaChatFeed(
            conversationId: 'chat',
            messages: [
              _source.copyWith(
                text: '',
                recall: (text: _source.text, atMs: 1000),
              ),
              const LunaChatMessage(
                id: 'answer',
                sender: LunaMessageSender.user,
                text: '等等',
                replyToMessageId: 'source',
              ),
              const LunaChatMessage(
                id: 'lost',
                sender: LunaMessageSender.user,
                text: '刚才呢',
                replyToMessageId: 'missing',
              ),
            ],
          ),
        ),
      );
      expect(find.text(_source.text), findsNothing);
      expect(find.text('原消息已撤回'), findsOneWidget);
      expect(find.text('原消息不可用'), findsOneWidget);
      expect(find.byKey(LunaChatFeed.replyLinkKey('answer')), findsOneWidget);
      expect(find.byKey(LunaChatFeed.replyLinkKey('lost')), findsNothing);
    },
  );
}
