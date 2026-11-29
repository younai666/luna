import 'dart:ui' show SemanticsAction;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/screens/luna_diagnostics_screen.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';

void main() {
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

    await tester.tap(pickPhoto);
    await tester.pumpAndSettle();
    expect(sendEnabled(), isTrue);
    await tester.tap(send);
    await tester.pumpAndSettle();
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
