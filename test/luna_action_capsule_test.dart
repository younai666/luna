import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_photo_actions.dart';
import 'package:luna/widgets/luna_text_menu.dart';

void main() {
  testWidgets('editable menu grows from paste to copy, paste and select all', (
    tester,
  ) async {
    final controller = TextEditingController();
    addTearDown(controller.dispose);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: Center(
            child: TextField(
              controller: controller,
              contextMenuBuilder: buildLunaTextMenu,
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
    await tester.tap(find.text('全选'));
    await tester.pumpAndSettle();
    expect(
      controller.selection,
      const TextSelection(baseOffset: 0, extentOffset: 9),
    );
  });

  testWidgets('sent message uses the liquid copy and select-all menu', (
    tester,
  ) async {
    const text = 'one two three';
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(
          body: LunaChatFeed(
            conversationId: 'fixture',
            messages: [
              LunaChatMessage(
                id: 'sent',
                sender: LunaMessageSender.user,
                text: text,
              ),
            ],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.longPress(find.text(text));
    await tester.pumpAndSettle();
    expect(find.byKey(LunaChatFeed.copyCapsuleKey), findsOneWidget);
    expect(find.byKey(LunaChatFeed.selectAllCapsuleKey), findsOneWidget);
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
    await tester.tap(find.text('保存'));
    await tester.pumpAndSettle();
    expect(save?.method, 'saveOriginalToGallery');
    expect((save?.arguments as Map?)?['path'], source);
    expect(find.text('保存'), findsNothing);
  });
}
