import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';

void main() {
  testWidgets('cover images decode for the taller or wider crop axis', (
    tester,
  ) async {
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetDevicePixelRatio);
    final Directory directory = Directory.systemTemp.createTempSync(
      'luna_cover_decode_',
    );
    addTearDown(() => directory.deleteSync(recursive: true));

    for (final (int width, int height) in <(int, int)>[(768, 384), (384, 768)]) {
      final File file = File('${directory.path}/$width-$height.png');
      await tester.runAsync(() async {
        final ui.PictureRecorder recorder = ui.PictureRecorder();
        ui.Canvas(recorder).drawColor(Colors.blue, BlendMode.src);
        final ui.Picture picture = recorder.endRecording();
        final ui.Image source = await picture.toImage(width, height);
        try {
          final bytes = (await source.toByteData(format: ui.ImageByteFormat.png))!;
          await file.writeAsBytes(bytes.buffer.asUint8List());
        } finally {
          source.dispose();
          picture.dispose();
        }
      });
      await tester.pumpWidget(
        MaterialApp(
          home: Center(
            child: SizedBox.square(
              dimension: 100.0,
              child: LunaCoverFileImage(path: file.path),
            ),
          ),
        ),
      );
      final ImageProvider provider =
          tester.widget<Image>(find.byType(Image)).image;
      ui.Image? decoded;
      for (int attempt = 0; attempt < 100 && decoded == null; attempt++) {
        await tester.runAsync(
          () => Future<void>.delayed(const Duration(milliseconds: 10)),
        );
        await tester.pump();
        decoded = tester.widget<RawImage>(find.byType(RawImage)).image;
      }
      expect(decoded, isNotNull);
      expect(decoded!.width, width > height ? 256 : 128);
      expect(decoded.height, width > height ? 128 : 256);
      await tester.pumpWidget(const SizedBox.shrink());
      await provider.evict();
    }
    await tester.pumpWidget(const SizedBox.shrink());
  });

  testWidgets('only a new conversation launches its first bubble', (tester) async {
    const LunaChatMessage message = LunaChatMessage(
      id: 'msg_1',
      sender: LunaMessageSender.user,
      text: '一条消息',
    );
    String? conversation;
    String? entryMessage;
    List<LunaChatMessage> messages = const <LunaChatMessage>[];
    late StateSetter update;

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: StatefulBuilder(
            builder: (context, setState) {
              update = setState;
              return LunaChatFeed(
                conversationId: conversation,
                conversationEntryMessageId: entryMessage,
                messages: messages,
              );
            },
          ),
        ),
      ),
    );

    final Finder bubble = find.byKey(LunaChatFeed.userBubbleKey(message.id));
    final Finder launch = find.ancestor(of: bubble, matching: find.byType(Opacity));
    update(() {
      conversation = 'chat_1';
      entryMessage = message.id;
      messages = const <LunaChatMessage>[message];
    });
    await tester.pump();
    expect(launch, findsOneWidget);
    await tester.pumpAndSettle();
    expect(bubble, findsOneWidget);
    expect(launch, findsNothing);

    update(() {
      conversation = null;
      entryMessage = null;
      messages = const <LunaChatMessage>[];
    });
    await tester.pumpAndSettle();
    update(() {
      conversation = 'chat_1';
      messages = const <LunaChatMessage>[message];
    });
    await tester.pump();
    expect(bubble, findsOneWidget);
    expect(launch, findsNothing);
    await tester.pumpAndSettle();
  });
}
