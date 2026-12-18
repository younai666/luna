import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';

void main() {
  testWidgets(
    'a multiline send follows the shrinking composer without a second bounce',
    (tester) async {
      final height = ValueNotifier(130.0);
      addTearDown(height.dispose);
      const sent = LunaChatMessage(
        id: 'sent',
        text: '第一行\n第二行\n第三行\n第四行',
        sender: LunaMessageSender.user,
      );
      final history = [
        for (var i = 0; i < 24; i++)
          LunaChatMessage(
            id: 'm$i',
            text: '消息$i',
            sender: LunaMessageSender.ai,
          ),
      ];
      Future<void> show(bool send) => tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: LunaChatFeed(
              conversationId: 'multiline',
              conversationEntryMessageId: send ? sent.id : null,
              inputBarHeightListenable: height,
              messages: [...history, if (send) sent],
            ),
          ),
        ),
      );
      await show(false);
      await tester.pumpAndSettle();
      final pos = tester
          .state<ScrollableState>(find.byType(Scrollable))
          .position;
      await show(true);
      await tester.pump(const Duration(milliseconds: 16));
      final bubble = find.byKey(LunaChatFeed.userBubbleKey(sent.id));
      var highest = tester.getBottomRight(bubble).dy;
      for (var frame = 1; frame <= 20; frame++) {
        final t = const Cubic(.18, .96, .28, 1).transform(frame / 20);
        height.value = 130 - 74 * t;
        await tester.pump(const Duration(milliseconds: 16));
        expect(pos.pixels, lessThanOrEqualTo(pos.maxScrollExtent + 1));
        final y = tester.getBottomRight(bubble).dy;
        if (y < highest) highest = y;
      }
      await tester.pumpAndSettle();
      expect(pos.extentAfter, closeTo(0, .5));
      expect(tester.getBottomRight(bubble).dy, closeTo(highest, 1));
    },
  );

  testWidgets('IME, expanding editor and panel handoff follow only the tail', (
    tester,
  ) async {
    final panel = ValueNotifier(0.0);
    final height = ValueNotifier(56.0);
    addTearDown(panel.dispose);
    addTearDown(height.dispose);
    addTearDown(tester.view.resetViewInsets);
    final rows = [
      for (var i = 0; i < 60; i++)
        LunaChatMessage(
          id: 'm$i',
          text: '消息$i',
          sender: LunaMessageSender.user,
        ),
    ];
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          resizeToAvoidBottomInset: false,
          body: LunaChatFeed(
            conversationId: 'ime',
            messages: rows,
            drawerHeightListenable: panel,
            inputBarHeightListenable: height,
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    final pos = tester.state<ScrollableState>(find.byType(Scrollable)).position;
    final last = find.byKey(LunaChatFeed.userBubbleKey('m59'));
    final initial = tester.getBottomLeft(last).dy;
    for (final inset in [70, 140, 230]) {
      tester.view.viewInsets = FakeViewPadding(
        bottom: inset * tester.view.devicePixelRatio,
      );
      await tester.pump();
      await tester.pump();
      expect(pos.extentAfter, closeTo(0, .5));
    }
    final raised = tester.getBottomLeft(last).dy;
    expect(raised, closeTo(initial - 222, 1));
    panel.value = 230;
    tester.view.resetViewInsets();
    await tester.pumpAndSettle();
    expect(tester.getBottomLeft(last).dy, closeTo(raised, .5));
    height.value = 104;
    await tester.pumpAndSettle();
    expect(tester.getBottomLeft(last).dy, closeTo(raised - 48, .5));
    await tester.drag(find.byType(CustomScrollView), const Offset(0, 410));
    await tester.pumpAndSettle();
    final old = pos.pixels;
    expect(pos.extentAfter, greaterThan(200));
    panel.value = 300;
    height.value = 126;
    await tester.pumpAndSettle();
    expect(pos.pixels, closeTo(old, .5));
  });

  testWidgets(
    'gallery pages across senders, locks on zoom and pulls down to close',
    (tester) async {
      final dir = Directory.systemTemp.createTempSync('luna_gallery_');
      addTearDown(() => dir.deleteSync(recursive: true));
      final file = File('${dir.path}/pixel.png')
        ..writeAsBytesSync(
          base64Decode(
            'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4lxLyHwAG0AK2KKWOEgAAAABJRU5ErkJggg==',
          ),
        );
      final photo = LunaPickedPhoto(path: file.path, name: 'pixel');
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: LunaChatFeed(
              conversationId: 'photos',
              messages: [
                LunaChatMessage(
                  id: 'mine',
                  sender: LunaMessageSender.user,
                  text: '',
                  photos: [photo],
                ),
                LunaChatMessage(
                  id: 'gone',
                  sender: LunaMessageSender.ai,
                  text: '',
                  photos: [photo],
                  recall: (text: '', atMs: 1000),
                ),
                LunaChatMessage(
                  id: 'theirs',
                  sender: LunaMessageSender.ai,
                  text: '',
                  photos: [photo],
                ),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(
        find.byWidgetPredicate((w) => w is Hero && w.tag == ('mine', 0)),
      );
      await tester.pumpAndSettle();
      final pages = find.byType(PageView);
      final controller = tester.widget<PageView>(pages).controller!;
      expect(controller.page, 0);
      expect(
        tester.widget<PageView>(pages).childrenDelegate.estimatedChildCount,
        2,
      );
      await tester.drag(pages, const Offset(-560, 0));
      await tester.pumpAndSettle();
      expect(controller.page, 1);
      final viewer = find.byType(InteractiveViewer);
      Future<void> doubleTap() async {
        await tester.tap(viewer);
        await tester.pump(const Duration(milliseconds: 80));
        await tester.tap(viewer);
        await tester.pumpAndSettle();
      }

      await doubleTap();
      expect(tester.widget<InteractiveViewer>(viewer).panEnabled, isTrue);
      await tester.drag(viewer, const Offset(540, 0));
      await tester.pumpAndSettle();
      expect(controller.page, 1);
      await doubleTap();
      expect(tester.widget<InteractiveViewer>(viewer).panEnabled, isFalse);
      final cancelled = await tester.startGesture(tester.getCenter(viewer));
      await cancelled.moveBy(const Offset(0, 40));
      await cancelled.moveBy(const Offset(0, 160));
      await tester.pump();
      await cancelled.cancel();
      await tester.pumpAndSettle();
      expect(viewer, findsOneWidget);
      expect(controller.page, 1);
      await tester.drag(viewer, const Offset(0, 210));
      await tester.pumpAndSettle();
      expect(viewer, findsNothing);
    },
  );

  testWidgets(
    'prepending variable height history keeps the current bubble anchored',
    (tester) async {
      final rows = [
        for (var i = 0; i < 80; i++)
          LunaChatMessage(
            id: 'msg_$i',
            sender: LunaMessageSender.user,
            sentAtMs: DateTime(
              2026,
              12,
              i < 40 ? 12 : 13,
              1,
              i % 40,
            ).millisecondsSinceEpoch,
            replyToMessageId: i == 79 ? 'msg_4' : null,
            text: '第$i条' * (i % 7 + 1),
          ),
      ];
      var history = rows.sublist(40);
      late StateSetter update;
      var reads = 0;
      String? external;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StatefulBuilder(
              builder: (context, setState) {
                update = setState;
                return LunaChatFeed(
                  conversationId: 'chat',
                  messages: history,
                  earlierQuote: (id) => rows[4],
                  onEarlierQuote: (id) => external = id,
                  onEarlier: history.length == 40
                      ? () async {
                          reads++;
                        }
                      : null,
                );
              },
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      final scroll = tester
          .state<ScrollableState>(find.byType(Scrollable))
          .position;
      final quote = find.byKey(LunaChatFeed.replyLinkKey('msg_79'));
      await tester.tap(quote);
      expect(external, 'msg_4');
      external = null;
      scroll.jumpTo(200);
      await tester.pumpAndSettle();
      expect(reads, greaterThan(0));
      final anchor = find.byKey(LunaChatFeed.userBubbleKey('msg_45'));
      final y = tester.getTopLeft(anchor).dy;
      update(() => history = rows);
      await tester.pumpAndSettle();
      expect(tester.getTopLeft(anchor).dy, closeTo(y, 1));
      expect(scroll.minScrollExtent, lessThan(-500));
      scroll.jumpTo(-300);
      await tester.pumpAndSettle();
      expect(find.byKey(LunaChatFeed.userBubbleKey('msg_38')), findsOneWidget);
      scroll.jumpTo(scroll.maxScrollExtent);
      await tester.pumpAndSettle();
      await tester.tap(quote);
      await tester.pumpAndSettle();
      expect(external, isNull);
      expect(
        find.byKey(LunaChatFeed.userBubbleKey('msg_4')).hitTestable(),
        findsOneWidget,
      );
    },
  );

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

  for (final (withOpening, restored, group) in [
    (false, true, false),
    (true, true, false),
    (true, false, false),
    (true, false, true),
  ]) {
    testWidgets(
      'first live send launches: opening=$withOpening restored=$restored group=$group',
      (tester) async {
        const opening = LunaChatMessage(
          id: 'opening',
          sender: LunaMessageSender.ai,
          text: '嗨',
        );
        const sent = LunaChatMessage(
          id: 'local',
          sender: LunaMessageSender.user,
          text: '晚上好',
          sentAtMs: 10000,
        );
        final controller = group ? LunaGroupFeedController() : null;
        if (controller != null) addTearDown(controller.dispose);
        Future<void> show(bool sending) => tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: LunaChatFeed(
                conversationId: sending ? 'new' : null,
                conversationEntryMessageId: sending ? sent.id : null,
                groupController: controller,
                groupSpeakerFor: group
                    ? (_) => (name: '小林', avatarPath: '')
                    : null,
                suppressNextEntranceAnimation: restored || (group && !sending),
                messages: [if (withOpening) opening, if (sending) sent],
              ),
            ),
          ),
        );
        await show(false);
        await tester.pumpAndSettle();
        await show(true);
        final bubble = find.byKey(LunaChatFeed.userBubbleKey(sent.id));
        final x = tester.getTopLeft(bubble).dx;
        if (withOpening) {
          expect(
            find.ancestor(
              of: find.byKey(LunaChatFeed.aiBubbleKey(opening.id)),
              matching: find.byWidgetPredicate(
                (w) => w is FadeTransition && w.child is AnimatedBuilder,
              ),
            ),
            findsNothing,
          );
        }
        await tester.pump(const Duration(milliseconds: 80));
        await show(true);
        await tester.pumpAndSettle();
        expect(x, greaterThan(tester.getTopLeft(bubble).dx + 5));
      },
    );
  }

  for (final group in [false, true]) {
    testWidgets('first local send survives lazy history layout: group=$group', (
      tester,
    ) async {
      final controller = group ? LunaGroupFeedController() : null;
      if (controller != null) addTearDown(controller.dispose);
      const sent = LunaChatMessage(
        id: 'sent',
        sender: LunaMessageSender.user,
        text: '我回来了',
      );
      final loaded = [
        for (var i = 0; i < 80; i++)
          LunaChatMessage(
            id: 'prior$i',
            sender: LunaMessageSender.user,
            text: '之前的消息$i',
          ),
        sent,
      ];
      Future<void> show(bool ready) => tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: LunaChatFeed(
              conversationId: ready ? 'live' : null,
              conversationEntryMessageId: ready ? sent.id : null,
              messages: ready ? loaded : const [],
              groupController: controller,
              groupSpeakerFor: group
                  ? (_) => (name: '小林', avatarPath: '')
                  : null,
            ),
          ),
        ),
      );
      await show(false);
      await show(true);
      // The composer can rebuild before the lazy viewport reaches the last row.
      await show(true);
      final bubble = find.byKey(LunaChatFeed.userBubbleKey(sent.id));
      final positions = <double>[];
      for (var frame = 0; frame < 45; frame++) {
        await tester.pump(const Duration(milliseconds: 16));
        if (bubble.evaluate().isNotEmpty) {
          positions.add(tester.getTopLeft(bubble).dx);
        }
      }
      expect(positions.length, greaterThan(2));
      expect(positions.first, greaterThan(positions.last + 5));
      await tester.pumpAndSettle();
    });
  }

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
