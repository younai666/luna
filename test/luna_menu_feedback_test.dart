import 'dart:ui' show SemanticsAction;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/screens/luna_diagnostics_screen.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_cute_controls.dart';

Color _sendFill(WidgetTester tester) {
  final disk = tester.widget<Container>(
    find.descendant(
      of: find.byKey(LiquidGlassInputBar.sendButtonKey),
      matching: find.byType(Container),
    ),
  );
  return (disk.decoration! as BoxDecoration).color!;
}

Finder _glyph(LunaGlyph glyph) => find.byWidgetPredicate(
  (widget) => widget is LunaGlyph && widget.drawsSameGlyph(glyph),
);

void main() {
  testWidgets('header toasts keep their text layout and anchor during entry', (
    tester,
  ) async {
    const trigger = Key('show-toast');
    final capsule = find.byKey(LunaGlassPageHeader.titleToastCapsuleKey);
    for (final start in [false, true]) {
      final title = start ? '我' : '生图模型';
      final message = start ? '当前已是最新版本' : '已保存生图配置';
      await tester.pumpWidget(
        MaterialApp(
          key: ValueKey(start),
          home: Scaffold(
            body: Column(
              children: [
                LunaGlassPageHeader(title: title, alignTitleStart: start),
                Builder(
                  builder: (context) => TextButton(
                    key: trigger,
                    onPressed: () => showLunaToast(context, message),
                    child: const Text('显示提示'),
                  ),
                ),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      final restingTitle = tester.getRect(find.text(title));
      final label = find.text(message);
      await tester.tap(find.byKey(trigger));
      final textHeights = <double>[];
      for (var frame = 0; frame < 24; frame++) {
        await tester.pump(const Duration(milliseconds: 16));
        if (label.evaluate().isEmpty) continue;
        textHeights.add(tester.getSize(label).height);
        final bounds = tester.getRect(capsule);
        expect(
          start ? bounds.left : bounds.center.dx,
          closeTo(start ? restingTitle.left : restingTitle.center.dx, .1),
        );
      }
      expect(textHeights.length, greaterThan(3));
      expect(textHeights, everyElement(closeTo(textHeights.last, .1)));
      expect(textHeights.last, lessThan(24));
      dismissLunaToast();
      await tester.pumpAndSettle();
      expect(capsule, findsNothing);
      expect(find.text(title), findsOneWidget);
    }
  });

  testWidgets('settings rows pin chevrons with different titles and values', (
    tester,
  ) async {
    const cardKey = Key('alignment-card');
    const rows = <Key>[
      Key('short-title'),
      Key('long-title'),
      Key('actions-row'),
    ];
    const titles = ['模型', '较长的自定义角色名称', 'Luna'];
    const values = ['', 'a-model-with-a-long-name-that-must-truncate', '默认'];
    for (final backdrop in [
      LunaColors.pureBlack,
      const Color(LunaColors.warmIvoryArgb),
      const Color(0xFFA5C8BB),
    ]) {
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            backgroundColor: backdrop,
            body: Center(
              child: LunaBackdropStyle(
                solidColor: backdrop,
                child: SizedBox(
                  width: 288,
                  child: LiquidGlassCard(
                    key: cardKey,
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        for (var i = 0; i < rows.length; i++)
                          LunaSettingsRow(
                            rowKey: rows[i],
                            icon: (color) => LunaGlyph.persona(color: color),
                            title: titles[i],
                            trailingText: values[i],
                            actions: i == 2
                                ? [
                                    IconButton(
                                      onPressed: () {},
                                      icon: const Icon(Icons.delete_outline),
                                    ),
                                  ]
                                : const [],
                            onTap: () {},
                          ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      final card = tester.getRect(find.byKey(cardKey));
      for (var i = 0; i < rows.length; i++) {
        final row = find.byKey(rows[i]);
        final arrow = find.descendant(
          of: row,
          matching: _glyph(const LunaGlyph.chevronRight()),
        );
        final arrowRect = tester.getRect(arrow);
        expect(tester.getSize(row).width, card.width);
        expect(arrowRect.right, closeTo(card.right - 18, .01));
        expect(tester.getTopLeft(find.text(titles[i])).dx, card.left + 52);
        if (values[i].isNotEmpty) {
          expect(
            tester.getRect(find.text(values[i])).right,
            closeTo(arrowRect.left - 6, .01),
          );
        }
        final glyph = tester.widget<LunaGlyph>(arrow);
        expect(LunaColors.isLight(glyph.color!), !LunaColors.isLight(backdrop));
      }
      expect(tester.takeException(), isNull);
    }
  });

  testWidgets(
    'send tint eases both ways and switches direction without jumping',
    (tester) async {
      final controller = TextEditingController();
      addTearDown(controller.dispose);
      final sent = <LunaOutgoingMessage>[];
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: Scaffold(
            body: Align(
              alignment: Alignment.bottomCenter,
              child: LiquidGlassInputBar(
                controller: controller,
                onSend: sent.add,
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      final send = find.byKey(LiquidGlassInputBar.sendButtonKey);
      final arrow = find.descendant(
        of: send,
        matching: _glyph(const LunaGlyph.upArrow()),
      );
      final idle = _sendFill(tester);
      final idleGlyph = tester.widget<LunaGlyph>(arrow).color;
      final tappable = tester.widget<GestureDetector>(
        find.descendant(of: send, matching: find.byType(GestureDetector)),
      );
      expect(tappable.onTap, isNull);

      controller.text = 'Ready';
      await tester.pump();
      expect(_sendFill(tester), idle);
      expect(tester.widget<LunaGlyph>(arrow).color, idleGlyph);
      await tester.pump(const Duration(milliseconds: 48));
      final halfway = _sendFill(tester);
      expect(halfway, allOf(isNot(idle), isNot(LunaColors.sakuraPink)));
      expect(
        tester.widget<LunaGlyph>(arrow).color,
        allOf(isNot(idleGlyph), isNot(LunaColors.pureWhite)),
      );

      controller.clear();
      await tester.pump();
      expect(_sendFill(tester), halfway);
      await tester.pump(const Duration(milliseconds: 48));
      final fading = _sendFill(tester);
      expect(fading, allOf(isNot(halfway), isNot(idle)));
      controller.text = 'Send this';
      await tester.pump();
      expect(_sendFill(tester), fading);
      await tester.pumpAndSettle();
      expect(_sendFill(tester), LunaColors.sakuraPink);

      await tester.tap(send);
      await tester.pump();
      expect(sent.single.text, 'Send this');
      expect(_sendFill(tester), LunaColors.sakuraPink);
      await tester.tap(send);
      expect(sent, hasLength(1));
      await tester.pump(const Duration(milliseconds: 48));
      expect(
        _sendFill(tester),
        allOf(isNot(LunaColors.sakuraPink), isNot(idle)),
      );
      await tester.pumpAndSettle();
      expect(_sendFill(tester), idle);
      expect(tester.widget<LunaGlyph>(arrow).color, idleGlyph);
    },
  );
  testWidgets('empty send leaves the composer menu open', (tester) async {
    final controller = TextEditingController();
    addTearDown(controller.dispose);
    final sent = <LunaOutgoingMessage>[];
    const photo = LunaPickedPhoto(path: '', name: 'Lantern');
    await tester.pumpWidget(
      MaterialApp(
        theme: buildLunaTheme(),
        home: Scaffold(
          body: Align(
            alignment: Alignment.bottomCenter,
            child: LiquidGlassInputBar(
              controller: controller,
              onSend: sent.add,
              onPhotoPickRequested: () async => photo,
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    bool sendEnabled() => tester
        .getSemantics(find.bySemanticsLabel('发送消息'))
        .getSemanticsData()
        .hasAction(SemanticsAction.tap);

    final more = find.byKey(LiquidGlassInputBar.plusButtonKey);
    final send = find.byKey(LiquidGlassInputBar.sendButtonKey);
    final pickPhoto = find.byKey(LiquidGlassInputBar.photoActionKey);
    expect(sendEnabled(), isFalse);
    await tester.tap(more);
    await tester.pumpAndSettle();
    expect(pickPhoto.hitTestable(), findsOneWidget);

    controller.text = ' \n ';
    await tester.pumpAndSettle();
    expect(sendEnabled(), isFalse);
    await tester.tapAt(tester.getCenter(send));
    await tester.pumpAndSettle();
    expect(pickPhoto.hitTestable(), findsOneWidget);
    expect(sent, isEmpty);

    final idle = _sendFill(tester);
    await tester.tap(pickPhoto);
    await tester.pump();
    expect(sendEnabled(), isTrue);
    expect(_sendFill(tester), idle);
    await tester.pumpAndSettle();
    expect(_sendFill(tester), LunaColors.sakuraPink);
    await tester.tap(send);
    await tester.pump();
    expect(sendEnabled(), isFalse);
    expect(_sendFill(tester), LunaColors.sakuraPink);
    await tester.pumpAndSettle();
    expect(_sendFill(tester), idle);
    expect(sent.single.photos, [photo]);
    expect(sent.single.text, isEmpty);
    expect(sendEnabled(), isFalse);

    controller.text = 'Lantern';
    await tester.pump();
    expect(sendEnabled(), isTrue);
    await tester.tap(send);
    await tester.pumpAndSettle();
    expect(sent.last.text, 'Lantern');
    expect(sendEnabled(), isFalse);
  });

  testWidgets('light composer keeps the empty and enabled send arrow legible', (
    tester,
  ) async {
    final controller = TextEditingController();
    addTearDown(controller.dispose);
    final sent = <LunaOutgoingMessage>[];
    const ivory = Color(LunaColors.warmIvoryArgb);
    await tester.pumpWidget(
      MaterialApp(
        theme: buildLunaTheme(),
        home: Scaffold(
          backgroundColor: ivory,
          body: LunaBackdropStyle(
            solidColor: ivory,
            child: Align(
              alignment: Alignment.bottomCenter,
              child: LiquidGlassInputBar(
                controller: controller,
                onSend: sent.add,
              ),
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    final send = find.byKey(LiquidGlassInputBar.sendButtonKey);
    final arrow = find.descendant(
      of: send,
      matching: _glyph(const LunaGlyph.upArrow()),
    );
    void expectDarkLegibleArrow() {
      final fill = _sendFill(tester);
      final ink = Color.alphaBlend(
        tester.widget<LunaGlyph>(arrow).color!,
        fill,
      );
      expect(
        (fill.computeLuminance() + .05) / (ink.computeLuminance() + .05),
        greaterThan(4.5),
      );
    }

    final idle = _sendFill(tester);
    expectDarkLegibleArrow();
    await tester.tap(send);
    expect(sent, isEmpty);

    await tester.enterText(find.byType(TextField), 'Ready');
    await tester.pumpAndSettle();
    expect(_sendFill(tester), LunaColors.sakuraPink);
    expectDarkLegibleArrow();
    await tester.tap(send);
    expect(sent.single.text, 'Ready');
    await tester.pumpAndSettle();
    expect(_sendFill(tester), idle);
  });

  testWidgets('About Luna has one settings entry and retains the sheet', (
    tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(theme: buildLunaTheme(), home: const SettingsScreen()),
    );
    await tester.pumpAndSettle();
    final row = find.byKey(SettingsScreen.aboutRowKey);
    await tester.ensureVisible(row);
    await tester.pumpAndSettle();
    expect(
      find.bySemanticsLabel(RegExp(r'^关于 Luna(?:\n.*)?$')),
      findsOneWidget,
    );
    await tester.tap(row);
    await tester.pumpAndSettle();
    expect(find.text('作者 · younai666'), findsOneWidget);
  });

  testWidgets('canceling the glass log confirmation keeps the visible log', (
    tester,
  ) async {
    LunaDiagnostics.record(LunaEvent.updateCheckFailed);
    await tester.pumpWidget(
      MaterialApp(theme: buildLunaTheme(), home: const LunaDiagnosticsScreen()),
    );
    await tester.pumpAndSettle();
    expect(find.text('检查更新失败'), findsOneWidget);
    await tester.tap(find.bySemanticsLabel('清空日志'));
    await tester.pumpAndSettle();
    expect(
      find.descendant(
        of: find.byType(Dialog),
        matching: find.byType(LiquidGlassCard),
      ),
      findsOneWidget,
    );
    expect(find.text('清空日志？'), findsOneWidget);
    await tester.tap(find.text('取消'));
    await tester.pumpAndSettle();
    expect(find.byType(Dialog), findsNothing);
    expect(find.text('检查更新失败'), findsOneWidget);
  });

  testWidgets('logs filter by category and copy one expanded event', (
    tester,
  ) async {
    String? copied;
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      if (call.method == 'Clipboard.setData') {
        copied = (call.arguments as Map)['text'] as String;
      }
      return null;
    });
    addTearDown(
      () => messenger.setMockMethodCallHandler(SystemChannels.platform, null),
    );
    LunaDiagnostics.record(
      LunaEvent.chatRateLimited,
      statusCode: 429,
      latencyMs: 32,
    );
    LunaDiagnostics.record(LunaEvent.updateFound);
    await tester.pumpWidget(
      MaterialApp(theme: buildLunaTheme(), home: const LunaDiagnosticsScreen()),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('全部分类'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('对话'));
    await tester.pumpAndSettle();
    expect(find.text('发现新版本'), findsNothing);
    await tester.tap(find.text('对话服务限流（HTTP 429）'));
    await tester.pumpAndSettle();
    expect(find.textContaining('耗时  32 ms'), findsOneWidget);
    await tester.tap(find.text('复制本条'));
    await tester.pumpAndSettle();
    expect(copied, contains('HTTP  429'));
    expect(copied, contains('耗时  32 ms'));
    expect(copied, isNot(contains('发现新版本')));
  });

  testWidgets('floating feedback stays centered when replaced mid-exit', (
    tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(
        theme: buildLunaTheme(),
        home: Scaffold(
          body: Builder(
            builder: (context) => Column(
              children: [
                TextButton(
                  onPressed: () => showLunaToast(context, '已保存到相册'),
                  child: const Text('show'),
                ),
                TextButton(
                  onPressed: () =>
                      showLunaToast(context, '暂时无法读取这张图片', isError: true),
                  child: const Text('replace'),
                ),
              ],
            ),
          ),
        ),
      ),
    );

    final first = find.text('已保存到相册');
    final second = find.text('暂时无法读取这张图片');
    await tester.tap(find.text('show'));
    await tester.pumpAndSettle();
    final capsule = find.ancestor(
      of: first,
      matching: find.byType(LiquidGlassBackdrop),
    );
    expect(
      tester.getCenter(first).dx,
      closeTo(tester.getCenter(capsule).dx, .1),
    );
    final visibleText = tester.widget<RichText>(
      find.descendant(of: first, matching: find.byType(RichText)),
    );
    expect(visibleText.text.style?.decoration, TextDecoration.none);
    await tester.tap(first);
    await tester.pump(const Duration(milliseconds: 55));

    await tester.tap(find.text('replace'));
    await tester.pumpAndSettle();
    expect(first, findsNothing);
    expect(find.bySemanticsLabel('暂时无法读取这张图片'), findsOneWidget);
    expect(tester.widget<Text>(second).textAlign, TextAlign.center);
    await tester.tap(second);
    await tester.pumpAndSettle();
    expect(second, findsNothing);
  });
}
