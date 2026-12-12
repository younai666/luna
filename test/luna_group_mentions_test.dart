import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_group_mention_controller.dart';
import 'package:luna/widgets/luna_reply_excerpt.dart';
import 'package:luna/widgets/luna_surface.dart';

TextEditingValue _edit(
  String text, {
  int? cursor,
  TextRange composing = TextRange.empty,
}) => TextEditingValue(
  text: text,
  selection: TextSelection.collapsed(offset: cursor ?? text.length),
  composing: composing,
);

void main() {
  test('avatar mentions insert at the caret and keep existing tags intact', () {
    final controller = LunaGroupMentionController();
    addTearDown(controller.dispose);
    controller.value = _edit('问后文', cursor: 1);
    expect(controller.insertAtSelection('林晚', 'lin'), isTrue);
    expect(controller.text, '问@林晚 后文');
    controller.selection = const TextSelection.collapsed(offset: 2);
    expect(controller.insertAtSelection('阿泽', 'ze'), isTrue);
    expect(controller.text, '问@林晚 @阿泽 后文');
    expect(controller.mentionedCardIds, ['lin', 'ze']);
    expect(controller.mentions.map((tag) => tag.start), [1, 5]);
  });

  testWidgets(
    'group avatar gestures and anchored reaction roster are distinct',
    (tester) async {
      final actions = <String>[];
      const event = LunaChatMessage(
        id: 'event',
        sender: LunaMessageSender.user,
        isSystemEvent: true,
        text: '秋禾拍了拍“林晚”',
      );
      const reacted = LunaChatMessage(
        id: 'ai',
        sender: LunaMessageSender.ai,
        senderCardId: 'lin',
        senderName: '林晚',
        text: '😀@秋禾 进来坐。',
        mentionsUser: true,
        groupMentionRanges: [(start: 2, end: 5, cardId: null)],
        groupReactions: {'ze': '😂', 'mo': '😂'},
      );
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(accentColor: Colors.teal),
          home: Scaffold(
            body: LunaChatFeed(
              conversationId: 'oak',
              messages: const [event, reacted],
              groupSpeakerFor: (_) => (name: '林晚', avatarPath: ''),
              groupAvatarActionsFor: (_) => (
                onOpen: () => actions.add('open'),
                onMention: () => actions.add('mention'),
                onPat: () {
                  actions.add('pat');
                  return true;
                },
              ),
              groupReactionNameFor: (card) => card == 'ze' ? '阿泽' : '墨墨',
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byKey(LunaChatFeed.userBubbleKey('event')), findsNothing);
      expect(find.text(event.text), findsOneWidget);
      final mention = tester.widget<Text>(find.text(reacted.text));
      final highlighted = (mention.textSpan as TextSpan).children![1];
      expect(highlighted.toPlainText(), '@秋禾');
      expect(highlighted.style?.color, isNotNull);

      final avatar = find.byKey(const ValueKey('luna_group_avatar_ai'));
      await tester.tap(avatar);
      await tester.pump(const Duration(milliseconds: 50));
      await tester.tap(avatar);
      await tester.pumpAndSettle();
      expect(actions, ['pat']);
      await tester.longPress(avatar);
      await tester.pumpAndSettle();
      expect(actions, ['pat', 'mention']);
      await tester.tap(avatar);
      await tester.pump(const Duration(milliseconds: 330));
      expect(actions, ['pat', 'mention', 'open']);

      final badge = find.byKey(LunaChatFeed.reactionBadgeKey('ai'));
      final badgeTop = tester.getTopLeft(badge).dy;
      await tester.tap(badge);
      await tester.pumpAndSettle();
      final names = find.text('😂 阿泽、墨墨');
      expect(names, findsOneWidget);
      expect(tester.getBottomLeft(names).dy, lessThan(badgeTop));
      final roster = tester.widget<LunaSurface>(
        find.byKey(const Key('luna_group_reaction_roster')),
      );
      expect(roster.overlayStyle, LiquidGlassOverlayStyle.frosted);
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(names, findsNothing);
      await tester.tap(badge);
      await tester.pumpAndSettle();
      await tester.tapAt(const Offset(12, 24));
      await tester.pumpAndSettle();
      expect(names, findsNothing);
    },
  );

  testWidgets(
    'reaction count uses an adaptive foreground and translucent fill',
    (tester) async {
      for (final (backdrop, ink) in [
        (const Color(LunaColors.warmIvoryArgb), LunaColors.ivoryForeground),
        (LunaColors.pureBlack, LunaColors.pureWhite),
        (null, LunaColors.pureWhite),
      ]) {
        await tester.pumpWidget(
          MaterialApp(
            theme: buildLunaTheme(accentColor: Colors.teal),
            home: Scaffold(
              body: LunaBackdropStyle(
                solidColor: backdrop,
                child: LunaChatFeed(
                  conversationId: 'oak',
                  messages: const [
                    LunaChatMessage(
                      id: 'reacted',
                      sender: LunaMessageSender.user,
                      text: '贴好了',
                      groupReactions: {'ze': '👍', 'mo': '👍'},
                    ),
                  ],
                  groupSpeakerFor: (_) => (name: '阿泽', avatarPath: ''),
                ),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        final badge = find.byKey(LunaChatFeed.reactionBadgeKey('reacted'));
        final frame = tester.widget<DecoratedBox>(
          find.descendant(
            of: badge,
            matching: find.byWidgetPredicate(
              (widget) =>
                  widget is DecoratedBox &&
                  widget.decoration is ShapeDecoration,
            ),
          ),
        );
        final tint = (frame.decoration as ShapeDecoration).color!;
        final paletteColor = ink == LunaColors.ivoryForeground
            ? LunaColors.pureWhite
            : LunaColors.defaultBackground;
        expect(tint.withValues(alpha: 1), paletteColor);
        expect(tint.a, inExclusiveRange(0, 1));
        expect(
          tester.widget<Text>(find.text('👍 2')).style?.color,
          LunaBackdropStyle.glassForegroundOf(tester.element(badge)),
        );
      }
    },
  );

  testWidgets(
    'group history keeps scroll position and can seek past a full page',
    (tester) async {
      final controller = LunaGroupFeedController();
      addTearDown(controller.dispose);
      LunaChatMessage row(int i, {bool mention = false}) => LunaChatMessage(
        id: 'row-$i',
        sender: LunaMessageSender.ai,
        senderCardId: i.isEven ? 'lin' : 'ze',
        text: i % 3 == 0 ? '第 $i 条。' * 12 : '第 $i 条。',
        groupPosition: i,
        mentionsUser: mention,
      );
      final rows = List.generate(240, (i) => row(i + 1));
      Future<void> pump(List<LunaChatMessage> messages) => tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: LunaChatFeed(
              conversationId: 'oak',
              messages: messages,
              groupController: controller,
              groupSpeakerFor: (_) => (name: '群友', avatarPath: ''),
            ),
          ),
        ),
      );
      await pump(rows);
      await tester.pumpAndSettle();
      final scroll = tester.state<ScrollableState>(find.byType(Scrollable));
      scroll.position.jumpTo(scroll.position.maxScrollExtent - 420);
      await tester.pumpAndSettle();
      final readingAt = scroll.position.pixels;
      await pump([...rows, row(241), row(242, mention: true)]);
      await tester.pumpAndSettle();
      expect(scroll.position.pixels, closeTo(readingAt, 1));
      expect(controller.value, (count: 2, mentionsUser: true));

      controller.jumpToLatest();
      await tester.pumpAndSettle();
      expect(controller.value, (count: 0, mentionsUser: false));
      expect(scroll.position.extentAfter, lessThan(1));
      unawaited(controller.jumpToMessage('row-8'));
      final highlight = find.byKey(LunaChatFeed.replyHighlightKey('row-8'));
      for (var i = 0; i < 40 && highlight.evaluate().isEmpty; i++) {
        await tester.pump(const Duration(milliseconds: 40));
      }
      expect(highlight, findsOneWidget);
      expect(
        find.byKey(LunaChatFeed.aiBubbleKey('row-8')).hitTestable(),
        findsOneWidget,
      );
      await tester.pumpAndSettle();
    },
  );

  test('mention insertion preserves text after the caret and handles prefix and identical names', () {
    final controller = LunaGroupMentionController();
    addTearDown(controller.dispose);
    controller.value = _edit('问＠小鱼后文', cursor: 4);
    expect(controller.query?.text, '小鱼');
    expect(
      controller.insertMention(controller.query!, '小鱼干', 'fish-suffix'),
      isTrue,
    );
    expect(controller.text, '问@小鱼干 后文');
    expect(controller.mentionedCardIds, ['fish-suffix']);
    expect(controller.query, isNull);
    final end = controller.selection.end;
    controller.value = _edit(
      controller.text.replaceRange(end, end, '@'),
      cursor: end + 1,
    );
    controller.insertMention(controller.query!, '小鱼干', 'same-name');
    expect(controller.mentionedCardIds, ['fish-suffix', 'same-name']);
    final backspace = controller.selection.end;
    final edited = _edit(
      controller.text.replaceRange(backspace - 1, backspace, ''),
      cursor: backspace - 1,
    );
    controller.value = controller.backspaceFormatter.formatEditUpdate(
      controller.value,
      edited,
    );
    expect(controller.text, '问@小鱼干 后文');
    expect(controller.mentionedCardIds, ['fish-suffix']);
  });

  test('IME composition suppresses the picker until commit and invalidates only edited tokens', () {
    final controller = LunaGroupMentionController();
    addTearDown(controller.dispose);
    controller.value = _edit(
      '@xiao',
      composing: const TextRange(start: 1, end: 5),
    );
    expect(controller.query, isNull);
    controller.value = _edit('@小');
    expect(controller.query?.text, '小');
    controller.insertMention(controller.query!, '小鱼', 'fish');
    controller.value = _edit('${controller.text}@');
    controller.insertMention(
      controller.query!,
      LunaGroupMentionController.everyone,
      null,
    );
    expect(controller.isMentionAll, isTrue);
    controller.value = _edit(
      controller.text.replaceRange(2, 3, '雨'),
      cursor: 3,
      composing: const TextRange(start: 2, end: 3),
    );
    expect(controller.mentionedCardIds, isEmpty);
    expect(controller.isMentionAll, isTrue);
    expect(controller.query, isNull);
    controller.clear();
    expect(controller.mentions, isEmpty);
  });

  testWidgets('composer sends whole-tag backspace to the editing client', (
    tester,
  ) async {
    final controller = LunaGroupMentionController();
    addTearDown(controller.dispose);
    await tester.pumpWidget(
      MaterialApp(
        theme: buildLunaTheme(),
        home: Scaffold(
          body: Center(
            child: LiquidGlassInputBar(
              controller: controller,
              inputFormatters: [controller.backspaceFormatter],
            ),
          ),
        ),
      ),
    );
    await tester.showKeyboard(find.byType(TextField));
    tester.testTextInput.updateEditingValue(_edit('你好 @'));
    await tester.pump();
    controller.insertMention(controller.query!, '林晚', 'lin');
    await tester.pump();
    final editable = tester.element(find.byType(EditableText));
    final span = controller.buildTextSpan(
      context: editable,
      withComposing: true,
    );
    expect(span.children?.whereType<TextSpan>().last.style?.color, isNotNull);
    tester.testTextInput.updateEditingValue(_edit('你好 @林晚'));
    await tester.pump();
    expect(controller.text, '你好 ');
    expect(controller.mentionedCardIds, isEmpty);
    await tester.pumpWidget(const SizedBox.shrink());
  });

  testWidgets(
    'group feed retains each sender and shows the name in quoted sticker previews',
    (tester) async {
      const sticker = LunaStickerAttachment(
        filePath: '',
        thumbPath: '',
        isAnimated: true,
        width: 70,
        height: 70,
      );
      const messages = [
        LunaChatMessage(
          id: 'a',
          sender: LunaMessageSender.ai,
          senderCardId: 'lin',
          senderName: '林晚',
          text: '第一条',
          sentAtMs: 1800000000000,
        ),
        LunaChatMessage(
          id: 'b',
          sender: LunaMessageSender.ai,
          senderCardId: 'lin',
          senderName: '林晚',
          text: '接着说',
          sentAtMs: 1800000001000,
        ),
        LunaChatMessage(
          id: 'c',
          sender: LunaMessageSender.ai,
          senderCardId: 'yu',
          senderName: '雨',
          text: '另一位',
          sentAtMs: 1800000002000,
        ),
        LunaChatMessage(
          id: 'd',
          sender: LunaMessageSender.ai,
          senderCardId: 'lin',
          senderName: '林晚',
          sticker: sticker,
          sentAtMs: 1800000003000,
        ),
        LunaChatMessage(
          id: 'e',
          sender: LunaMessageSender.user,
          senderName: '我',
          text: '收到了',
          replyToMessageId: 'd',
          sentAtMs: 1800000004000,
        ),
      ];
      String? quoted;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: LunaChatFeed(
              conversationId: 'group_qa',
              messages: messages,
              groupSpeakerFor: (message) =>
                  (name: message.senderName!, avatarPath: ''),
              onReply: (id) => quoted = id,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byType(LunaCharacterAvatar), findsNWidgets(3));
      expect(
        find.descendant(
          of: find.byType(LunaReplyExcerpt),
          matching: find.text('林晚: [表情包]'),
        ),
        findsOneWidget,
      );
      await tester.drag(
        find.byKey(LunaChatFeed.aiBubbleKey('c')),
        const Offset(-95, 0),
      );
      await tester.pumpAndSettle();
      expect(quoted, 'c');
    },
  );
}
