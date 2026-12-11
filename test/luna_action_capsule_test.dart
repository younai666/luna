import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_action_capsule.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_photo_actions.dart';
import 'package:luna/widgets/luna_text_menu.dart';

void main() {
  setUp(() {
    LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
      surfaceStyle: 'liquid_glass',
    );
  });

  tearDown(() {
    LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance;
  });
  testWidgets('editable menu grows from paste to copy, paste and select all', (
    tester,
  ) async {
    final controller = TextEditingController();
    addTearDown(controller.dispose);
    await tester.pumpWidget(
      MaterialApp(
        theme: buildLunaTheme(),
        home: Scaffold(
          body: LunaBackdropStyle(
            solidColor: const Color(LunaColors.warmIvoryArgb),
            child: Center(
              child: TextField(
                controller: controller,
                contextMenuBuilder: buildLunaTextMenu,
              ),
            ),
          ),
        ),
      ),
    );
    final field = find.byType(TextField);
    await tester.longPress(field);
    await tester.pumpAndSettle();
    expect(find.text('粘贴'), findsOneWidget);
    expect(find.text('复制'), findsNothing);
    expect(find.text('全选'), findsNothing);
    tester.state<EditableTextState>(find.byType(EditableText)).hideToolbar();
    await tester.enterText(field, 'Luna chat');
    await tester.longPressAt(tester.getTopLeft(field) + const Offset(8, 25));
    await tester.pumpAndSettle();
    expect(find.text('复制'), findsOneWidget);
    expect(find.text('粘贴'), findsOneWidget);
    _expectRefractiveCapsule(tester);
    for (final label in ['复制', '粘贴', '全选']) {
      final action = find.text(label);
      expect(
        tester.widget<Text>(action).style?.color,
        LunaColors.ivoryForeground,
      );
      expect(
        LunaBackdropStyle.glassToneOf(tester.element(action)),
        LunaGlassTone.light,
      );
    }
    await tester.tap(find.text('全选'));
    await tester.pumpAndSettle();
    expect(
      controller.selection,
      const TextSelection(baseOffset: 0, extentOffset: 9),
    );
  });

  testWidgets('read-only selection follows the page glass tone', (
    tester,
  ) async {
    const body = 'Memory sample';
    for (final (surface, adaptive, tone, foreground) in [
      (
        const Color(LunaColors.warmIvoryArgb),
        true,
        LunaGlassTone.light,
        LunaColors.ivoryForeground,
      ),
      (
        const Color(LunaColors.warmIvoryArgb),
        false,
        LunaGlassTone.darkOverLight,
        LunaColors.pureWhite,
      ),
      (
        LunaColors.defaultBackground,
        true,
        LunaGlassTone.ambient,
        LunaColors.pureWhite,
      ),
      (null, true, LunaGlassTone.ambient, LunaColors.pureWhite),
    ]) {
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: Scaffold(
            body: LunaBackdropStyle(
              solidColor: surface,
              adaptiveGlass: adaptive,
              child: const Center(
                child: SelectableText(
                  body,
                  contextMenuBuilder: buildLunaTextMenu,
                ),
              ),
            ),
          ),
        ),
      );
      await tester.longPress(find.byType(SelectableText));
      await tester.pumpAndSettle();

      final copy = find.text('复制');
      expect(tester.widget<Text>(copy).style?.color, foreground);
      expect(LunaBackdropStyle.glassToneOf(tester.element(copy)), tone);
      _expectRefractiveCapsule(tester);
      expect(find.text('粘贴'), findsNothing);

      tester.state<EditableTextState>(find.byType(EditableText)).hideToolbar();
      await tester.pumpAndSettle();
    }
  });

  testWidgets('sent message selection capsule follows the chat backdrop', (
    tester,
  ) async {
    const text = 'one two three';
    final backdrop = ValueNotifier(const Color(LunaColors.warmIvoryArgb));
    addTearDown(backdrop.dispose);
    String? replyId;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ValueListenableBuilder<Color>(
            valueListenable: backdrop,
            builder: (context, color, child) =>
                LunaBackdropStyle(solidColor: color, child: child!),
            child: LunaChatFeed(
              conversationId: 'fixture',
              messages: const [
                LunaChatMessage(
                  id: 'sent',
                  sender: LunaMessageSender.user,
                  text: text,
                ),
              ],
              onReply: (id) => replyId = id,
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.longPress(find.text(text));
    await tester.pumpAndSettle();
    expect(find.byKey(LunaChatFeed.copyCapsuleKey), findsOneWidget);
    expect(find.byKey(LunaChatFeed.selectAllCapsuleKey), findsOneWidget);
    _expectRefractiveCapsule(tester);
    final labels = ['复制', '全选', '引用'].map(find.text).toList();
    for (final label in labels) {
      expect(
        tester.widget<Text>(label).style?.color,
        LunaColors.ivoryForeground,
      );
    }

    backdrop.value = LunaColors.defaultBackground;
    await tester.pumpAndSettle();
    for (final label in labels) {
      expect(tester.widget<Text>(label).style?.color, LunaColors.pureWhite);
    }

    await tester.tap(find.byKey(LunaChatFeed.replyCapsuleKey));
    await tester.pumpAndSettle();
    expect(replyId, 'sent');
    expect(find.byKey(LunaChatFeed.copyCapsuleKey), findsNothing);
  });

  testWidgets('selection drag moves the glass and action labels together', (
    tester,
  ) async {
    const message = 'Earlier words are followed by several other words';
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(
          body: LunaChatFeed(
            conversationId: 'fixture',
            messages: [
              LunaChatMessage(
                id: 'sent',
                sender: LunaMessageSender.user,
                text: message,
              ),
            ],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.longPressAt(
      tester.getTopLeft(find.text(message)) + const Offset(8, 8),
    );
    await tester.pumpAndSettle();

    final glass = find.descendant(
      of: find.byType(LunaActionCapsule),
      matching: find.byType(LiquidGlassBackdrop),
    );
    final copy = find.text('复制');
    final start = tester.getCenter(glass);
    final labelOffset = tester.getCenter(copy) - start;
    final gesture = await tester.startGesture(
      tester.getCenter(find.byKey(LunaChatFeed.selectionEndHandleKey)),
    );
    await gesture.moveBy(const Offset(95, 0));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 40));
    final moving = tester.getCenter(glass);
    expect(moving.dx, greaterThan(start.dx));
    expect(
      (tester.getCenter(copy) - moving - labelOffset).distance,
      lessThan(.1),
    );

    await gesture.up();
    await tester.pumpAndSettle();
    final settled = tester.getCenter(glass);
    expect(settled.dx, greaterThan(moving.dx));
    expect(
      (tester.getCenter(copy) - settled - labelOffset).distance,
      lessThan(.1),
    );
  });

  testWidgets('save action hands the original source path to Android', (
    tester,
  ) async {
    const channel = MethodChannel('com.luna.luna/media');
    const source = '/data/user/0/luna/files/luna_core/original.gif';
    MethodCall? save;
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(channel, (call) async {
      save = call;
      return null;
    });
    addTearDown(() => messenger.setMockMethodCallHandler(channel, null));
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(
          body: Center(
            child: LunaPhotoActions(
              path: source,
              child: SizedBox.square(key: Key('photo'), dimension: 80),
            ),
          ),
        ),
      ),
    );
    await tester.longPressAt(tester.getCenter(find.byKey(const Key('photo'))));
    await tester.pumpAndSettle();
    _expectRefractiveCapsule(tester);
    await tester.tap(find.text('保存'));
    await tester.pumpAndSettle();
    expect(save?.method, 'saveOriginalToGallery');
    expect((save?.arguments as Map?)?['path'], source);
    expect(find.text('保存'), findsNothing);
  });
}

void _expectRefractiveCapsule(WidgetTester tester) {
  final capsule = find.byType(LunaActionCapsule);
  final card = tester.widget<LiquidGlassCard>(
    find.descendant(of: capsule, matching: find.byType(LiquidGlassCard)),
  );
  final renderer = find.descendant(
    of: capsule,
    matching: find.byType(LiquidGlassBackdrop),
  );
  final optics = tester.widget<LiquidGlassBackdrop>(renderer);
  final geometry = optics.geometryBuilder(tester.getSize(renderer));
  expect(card.overlayStyle, LiquidGlassOverlayStyle.clear);
  expect(geometry.overlayStyle, LiquidGlassOverlayStyle.clear);
  expect(geometry.frostStrength, 0);
}
