import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/appearance_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_reply_excerpt.dart';

const _migrated = AppearanceConfigDto(
  presetId: 'custom',
  accentColor: 0xFFF973A8,
  chatBgColor: 0xFF070F1E,
  chatBgImagePath: '',
  settingsBgColor: 0xFF071714,
  settingsBgImagePath: '',
  userBubbleColor: 0xFF22518D,
  aiBubbleColor: 0xFF254452,
);

Finder _swatchRow(String title) => find.descendant(
  of: find.ancestor(of: find.text(title), matching: find.byType(Column)).first,
  matching: find.byType(AnimatedScale),
);

List<Color> _expectSwatchRow(
  WidgetTester tester,
  String title,
  int slot,
  int argb,
) {
  final dots = _swatchRow(title);
  expect(dots, findsNWidgets(6));
  expect(tester.widgetList<AnimatedScale>(dots).map((dot) => dot.scale > 1), [
    for (var i = 1; i <= 6; i++) i == slot,
  ], reason: title);
  final colors = tester
      .widgetList<DecoratedBox>(
        find.descendant(
          of: dots,
          matching: find.byWidgetPredicate((widget) {
            final decoration = widget is DecoratedBox
                ? widget.decoration
                : null;
            return decoration is BoxDecoration &&
                decoration.shape == BoxShape.circle &&
                decoration.color != null;
          }),
        ),
      )
      .map((box) => (box.decoration as BoxDecoration).color!)
      .toList();
  expect(colors[slot - 1], Color(argb), reason: title);
  return colors;
}

Color _pageBackground(WidgetTester tester) {
  final backdrop = tester.widget<AnimatedContainer>(
    find
        .descendant(
          of: find.byType(LunaPageBackdrop),
          matching: find.byType(AnimatedContainer),
        )
        .first,
  );
  return (backdrop.decoration as BoxDecoration).color!;
}

double _contrast(Color foreground, Color background) {
  final a = Color.alphaBlend(foreground, background).computeLuminance();
  final b = background.computeLuminance();
  return (math.max(a, b) + 0.05) / (math.min(a, b) + 0.05);
}

void main() {
  testWidgets('background rows select warm ivory independently', (
    tester,
  ) async {
    const ivory = 0xFFF4EBDD;
    final appearance = LunaRustBridge.appearanceConfig;
    final original = appearance.value;
    addTearDown(() => appearance.value = original);
    await tester.binding.setSurfaceSize(const Size(420, 920));
    addTearDown(() => tester.binding.setSurfaceSize(null));

    Brightness? statusIcons() => tester
        .widget<AnnotatedRegion<SystemUiOverlayStyle>>(
          find.byType(AnnotatedRegion<SystemUiOverlayStyle>).last,
        )
        .value
        .statusBarIconBrightness;

    appearance.value = _migrated;
    await tester.pumpWidget(const MaterialApp(home: AppearanceScreen()));
    await tester.pumpAndSettle();

    Future<void> select(String row, int slot) async {
      final swatch = _swatchRow(row).at(slot - 1);
      await tester.ensureVisible(swatch);
      await tester.pumpAndSettle();
      await tester.tap(swatch);
      await tester.pumpAndSettle();
    }

    await select('聊天背景', 2);
    _expectSwatchRow(tester, '聊天背景', 2, ivory);
    expect(appearance.value.chatBgColor, ivory);
    expect(_pageBackground(tester), Color(_migrated.settingsBgColor));
    expect(statusIcons(), Brightness.light);

    await select('设置背景', 2);
    _expectSwatchRow(tester, '设置背景', 2, ivory);
    expect(appearance.value.chatBgColor, ivory);
    expect(_pageBackground(tester), const Color(ivory));
    expect(statusIcons(), Brightness.dark);
    expect(
      tester.widget<Text>(find.text('外观')).style?.color,
      LunaColors.ivoryForeground,
    );

    await select('设置背景', 1);
    expect(_pageBackground(tester), Colors.black);
    expect(statusIcons(), Brightness.light);
    await tester.pumpWidget(
      const MaterialApp(
        home: LunaPageBackdrop(isChat: true, child: SizedBox.expand()),
      ),
    );
    await tester.pumpAndSettle();
    expect(_pageBackground(tester), const Color(ivory));
    expect(statusIcons(), Brightness.dark);

    appearance.value = const AppearanceConfigDto(
      presetId: 'custom',
      accentColor: 0xFFF973A8,
      chatBgColor: ivory,
      chatBgImagePath: 'assets/icon/luna_icon.png',
      settingsBgColor: 0xFF000000,
      settingsBgImagePath: '',
      userBubbleColor: LunaColors.defaultUserBubbleArgb,
      aiBubbleColor: LunaColors.defaultAiBubbleArgb,
    );
    await tester.pumpAndSettle();
    expect(find.byType(LunaCoverFileImage), findsOneWidget);
    expect(statusIcons(), Brightness.light);
  });

  testWidgets('restored swatches stay selected and recolor the open chat', (
    tester,
  ) async {
    final appearance = LunaRustBridge.appearanceConfig;
    final original = appearance.value;
    addTearDown(() => appearance.value = original);
    await tester.binding.setSurfaceSize(const Size(420, 920));
    addTearDown(() => tester.binding.setSurfaceSize(null));

    appearance.value = _migrated;
    await tester.pumpWidget(const MaterialApp(home: AppearanceScreen()));
    await tester.pumpAndSettle();
    final backgrounds = _expectSwatchRow(
      tester,
      '聊天背景',
      3,
      _migrated.chatBgColor,
    );
    expect(
      _expectSwatchRow(tester, '设置背景', 6, _migrated.settingsBgColor),
      backgrounds,
    );
    expect(backgrounds.first, Colors.black);
    final userColors = _expectSwatchRow(
      tester,
      '我的气泡',
      3,
      _migrated.userBubbleColor,
    );
    final aiColors = _expectSwatchRow(
      tester,
      'AI 气泡',
      1,
      _migrated.aiBubbleColor,
    );
    expect(_pageBackground(tester), Color(_migrated.settingsBgColor));

    const userMessage = LunaChatMessage(
      id: 'user',
      sender: LunaMessageSender.user,
      text: '今晚听雨。',
    );
    const aiMessage = LunaChatMessage(
      id: 'ai',
      sender: LunaMessageSender.ai,
      text: '好呀，我在。',
      replyToMessageId: 'user',
    );
    appearance.value = original;
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(
          body: LunaPageBackdrop(
            isChat: true,
            child: LunaChatFeed(
              conversationId: 'chat',
              messages: [userMessage, aiMessage],
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    Color bubbleColor(Key key) =>
        (tester.widget<Container>(find.byKey(key)).decoration as BoxDecoration)
            .color!;
    final userKey = LunaChatFeed.userBubbleKey(userMessage.id);
    final aiKey = LunaChatFeed.aiBubbleKey(aiMessage.id);
    expect(bubbleColor(aiKey), Color(original.aiBubbleColor));
    appearance.value = _migrated;
    await tester.pumpAndSettle();
    expect(_pageBackground(tester), Color(_migrated.chatBgColor));
    expect(bubbleColor(userKey), Color(_migrated.userBubbleColor));
    expect(bubbleColor(aiKey), Color(_migrated.aiBubbleColor));

    final bodyColor = tester
        .widget<Text>(find.text(aiMessage.text))
        .style!
        .color!;
    final quote = find.byType(LunaReplyExcerpt);
    final quoteColor = tester
        .widget<Text>(find.descendant(of: quote, matching: find.byType(Text)))
        .style!
        .color!;
    final quoteFrame = tester.widget<DecoratedBox>(
      find.ancestor(of: quote, matching: find.byType(DecoratedBox)).first,
    );
    final quoteFill = (quoteFrame.decoration as BoxDecoration).color!;
    for (final bubble in aiColors) {
      for (final background in backgrounds) {
        expect(_contrast(bubble, background), greaterThan(1.5));
      }
    }
    for (final bubble in [...userColors, ...aiColors]) {
      expect(_contrast(bodyColor, bubble), greaterThan(7));
      expect(
        _contrast(quoteColor, Color.alphaBlend(quoteFill, bubble)),
        greaterThan(5),
      );
    }
  });
}
