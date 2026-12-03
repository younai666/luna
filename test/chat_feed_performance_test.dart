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

    for (final (int width, int height) in <(int, int)>[
      (768, 384),
      (384, 768),
    ]) {
      final File file = File('${directory.path}/$width-$height.png');
      await tester.runAsync(() async {
        final ui.PictureRecorder recorder = ui.PictureRecorder();
        ui.Canvas(recorder).drawColor(Colors.blue, BlendMode.src);
        final ui.Picture picture = recorder.endRecording();
        final ui.Image source = await picture.toImage(width, height);
        try {
          final bytes = (await source.toByteData(
            format: ui.ImageByteFormat.png,
          ))!;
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
      final ImageProvider provider = tester
          .widget<Image>(find.byType(Image))
          .image;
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

  testWidgets(
    'large original images release cached pixels after the last view',
    (tester) async {
      final dir = Directory.systemTemp.createTempSync('luna_original_decode_');
      addTearDown(() => dir.deleteSync(recursive: true));
      const width = 2800;
      const height = 2300;
      final file = File('${dir.path}/original.png');
      await tester.runAsync(() async {
        final recorder = ui.PictureRecorder();
        final canvas = ui.Canvas(recorder)
          ..drawColor(Colors.blue, BlendMode.src);
        canvas.drawRect(
          const Rect.fromLTRB(1, 3, 13, 31),
          Paint()..color = Colors.red,
        );
        final picture = recorder.endRecording();
        final image = await picture.toImage(width, height);
        try {
          final bytes = (await image.toByteData(
            format: ui.ImageByteFormat.png,
          ))!;
          await file.writeAsBytes(bytes.buffer.asUint8List());
        } finally {
          image.dispose();
          picture.dispose();
        }
      });
      final provider = LunaOriginalFileImage(file);
      final cache = PaintingBinding.instance.imageCache;
      final originalCacheBytes = cache.currentSizeBytes;

      Future<void> views(int count) => tester.pumpWidget(
        MaterialApp(
          home: Row(
            children: [
              for (int index = 0; index < count; index++)
                Image(image: provider, width: 64, height: 64),
            ],
          ),
        ),
      );
      await views(2);
      final firstImage = find.byType(RawImage).first;
      ui.Image? pixels;
      for (int attempt = 0; attempt < 100 && pixels == null; attempt++) {
        await tester.runAsync(
          () => Future<void>.delayed(const Duration(milliseconds: 10)),
        );
        await tester.pump();
        pixels = tester.widget<RawImage>(firstImage).image;
      }
      expect(pixels, isNotNull);
      expect((pixels!.width, pixels.height), (width, height));
      expect(cache.currentSizeBytes - originalCacheBytes, width * height * 4);

      await views(1);
      expect(cache.statusForKey(provider).keepAlive, isTrue);
      expect(tester.widget<RawImage>(firstImage).image?.width, width);
      await views(0);
      expect(cache.statusForKey(provider).untracked, isTrue);
      expect(cache.currentSizeBytes, originalCacheBytes);
    },
  );

  testWidgets('only a new conversation launches its first bubble', (
    tester,
  ) async {
    const LunaChatMessage message = LunaChatMessage(
      id: 'msg_1',
      sender: LunaMessageSender.user,
      text: '一条消息',
    );
    String? conversation;
    String? entryMessage;
    bool hydrated = false;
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
                suppressNextEntranceAnimation: hydrated,
                messages: messages,
              );
            },
          ),
        ),
      ),
    );

    final Finder bubble = find.byKey(LunaChatFeed.userBubbleKey(message.id));
    final Finder launch = find.ancestor(
      of: bubble,
      matching: find.byWidgetPredicate(
        (widget) => widget is FadeTransition && widget.child is AnimatedBuilder,
      ),
    );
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
      hydrated = true;
      messages = const <LunaChatMessage>[message];
    });
    await tester.pump();
    expect(bubble, findsOneWidget);
    expect(launch, findsNothing);

    const next = LunaChatMessage(
      id: 'msg_2',
      sender: LunaMessageSender.user,
      text: '恢复后发送的消息',
    );
    update(() => messages = const [message, next]);
    await tester.pump();
    expect(
      find.ancestor(
        of: find.byKey(LunaChatFeed.userBubbleKey(next.id)),
        matching: find.byWidgetPredicate(
          (widget) =>
              widget is FadeTransition && widget.child is AnimatedBuilder,
        ),
      ),
      findsOneWidget,
    );
    await tester.pumpAndSettle();
  });
}
