import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:luna/main.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/appearance_screen.dart';
import 'package:luna/screens/character_memory_screen.dart';
import 'package:luna/screens/customize_screen.dart';
import 'package:luna/screens/image_model_screen.dart';
import 'package:luna/screens/immersive_mode_screen.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/screens/startup_agreement.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_liquid_sidebar.dart';
import 'package:luna/widgets/luna_model_key_island.dart';
import 'package:luna/widgets/luna_top_status_pill.dart';

import 'support/luna_test_io.dart';

Finder _findUserBubbles() => find.byWidgetPredicate((Widget w) {
  final Key? key = w.key;
  return key is ValueKey<String> && key.value.startsWith('luna_msg_user_');
});

Finder _findAiBubbles() => find.byWidgetPredicate((Widget w) {
  final Key? key = w.key;
  return key is ValueKey<String> && key.value.startsWith('luna_msg_ai_');
});

void _expectWhiteSparkle(WidgetTester tester, Key rowKey) {
  final sparkle = tester.widget<LunaGlyph>(
    find.descendant(
      of: find.byKey(rowKey),
      matching: _glyph(const LunaGlyph.sparkleStar()),
    ),
  );
  expect(sparkle.color, LunaColors.pureWhite);
}

const List<int> _kOnePixelPng = <int>[
  0x89,
  0x50,
  0x4E,
  0x47,
  0x0D,
  0x0A,
  0x1A,
  0x0A,
  0x00,
  0x00,
  0x00,
  0x0D,
  0x49,
  0x48,
  0x44,
  0x52,
  0x00,
  0x00,
  0x00,
  0x01,
  0x00,
  0x00,
  0x00,
  0x01,
  0x08,
  0x06,
  0x00,
  0x00,
  0x00,
  0x1F,
  0x15,
  0xC4,
  0x89,
  0x00,
  0x00,
  0x00,
  0x0A,
  0x49,
  0x44,
  0x41,
  0x54,
  0x78,
  0x9C,
  0x63,
  0x00,
  0x01,
  0x00,
  0x00,
  0x05,
  0x00,
  0x01,
  0x0D,
  0x0A,
  0x2D,
  0xB4,
  0x00,
  0x00,
  0x00,
  0x00,
  0x49,
  0x45,
  0x4E,
  0x44,
  0xAE,
  0x42,
  0x60,
  0x82,
];

Finder _glyph(LunaGlyph glyph) => find.byWidgetPredicate(
  (widget) => widget is LunaGlyph && widget.drawsSameGlyph(glyph),
);

void main() {
  final messenger =
      TestWidgetsFlutterBinding.ensureInitialized().defaultBinaryMessenger;
  const vault = MethodChannel('com.luna.luna/vault');
  setUp(() {
    // These tests exercise the main interface after the user has agreed.
    messenger.setMockMethodCallHandler(vault, (call) async {
      if (call.method == 'loadAgreementVersion') {
        return LunaStartupAgreement.version;
      }
      throw MissingPluginException();
    });
  });
  tearDown(() => messenger.setMockMethodCallHandler(vault, null));

  testWidgets(
    'LunaApp renders pure-black canvas, top Liquid Glass controls, zero clutter, and settles cleanly at rest',
    (WidgetTester tester) async {
      await tester.pumpWidget(const LunaApp());
      // Verifies zero unbounded repeating tickers at rest (0% idle GPU/CPU).
      await tester.pumpAndSettle();

      final Scaffold scaffold = tester.widget<Scaffold>(find.byType(Scaffold));
      expect(scaffold.backgroundColor, LunaColors.pureBlack);

      // Top-left sidebar button, top-center empty capsule, & top-right new-chat button exist.
      expect(find.byKey(LunaHomePage.topSidebarButtonKey), findsOneWidget);
      expect(find.byKey(LunaHomePage.topCenterCapsuleKey), findsOneWidget);
      expect(find.byKey(LunaHomePage.topNewChatButtonKey), findsOneWidget);

      final LunaTopStatusLiquidPill topPill = tester
          .widget<LunaTopStatusLiquidPill>(
            find.byKey(LunaHomePage.topCenterCapsuleKey),
          );
      expect(topPill.displayName, 'Luna');
      expect(topPill.isTyping, isFalse);
      expect(topPill.height, 44.0);
      expect(
        find.descendant(
          of: find.byKey(LunaHomePage.topCenterCapsuleKey),
          matching: find.text('Luna'),
        ),
        findsOneWidget,
      );
      final Rect leftBtnRect = tester.getRect(
        find.byKey(LunaHomePage.topSidebarButtonKey),
      );
      final Rect centerCapsuleRect = tester.getRect(
        find.byKey(LunaHomePage.topCenterCapsuleKey),
      );
      final Rect rightBtnRect = tester.getRect(
        find.byKey(LunaHomePage.topNewChatButtonKey),
      );
      final Size homeScreenSize =
          tester.view.physicalSize / tester.view.devicePixelRatio;
      expect(
        centerCapsuleRect.center.dx,
        closeTo(homeScreenSize.width * 0.5, 1.0),
      );
      expect(centerCapsuleRect.center.dy, closeTo(leftBtnRect.center.dy, 1.0));
      expect(centerCapsuleRect.center.dy, closeTo(rightBtnRect.center.dy, 1.0));

      // Input bar controls exist; strictly zero mic, search, or avatar clutter.
      expect(find.byType(LiquidGlassInputBar), findsOneWidget);
      expect(find.byType(AnimatedSize), findsOneWidget);
      expect(find.byType(TextField), findsOneWidget);
      expect(find.byKey(LiquidGlassInputBar.plusButtonKey), findsOneWidget);
      expect(find.byKey(LiquidGlassInputBar.sendButtonKey), findsOneWidget);
      expect(find.byIcon(Icons.mic), findsNothing);
      expect(find.byIcon(Icons.mic_none), findsNothing);
      expect(find.byIcon(Icons.search), findsNothing);
      expect(find.byType(CircleAvatar), findsNothing);

      // Tap left `+` to flow out the secondary mini-capsule containing `照片`.
      await tester.tap(find.byKey(LiquidGlassInputBar.plusButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(LiquidGlassInputBar.photoActionKey), findsOneWidget);
      expect(find.text('照片'), findsOneWidget);

      // Tap `+` again to smoothly melt the mini-capsule back into the bar.
      await tester.tap(find.byKey(LiquidGlassInputBar.plusButtonKey));
      await tester.pumpAndSettle();

      // Multiline typing expands smoothly inside the capsule.
      await tester.enterText(find.byType(TextField), 'Line 1\nLine 2');
      await tester.pumpAndSettle();
      expect(find.text('Line 1\nLine 2'), findsOneWidget);

      // The active role keeps its draft when reopening the new-chat composer.
      await tester.tap(find.byKey(LunaHomePage.topNewChatButtonKey));
      await tester.pumpAndSettle();
      expect(find.text('Line 1\nLine 2'), findsOneWidget);
    },
  );

  testWidgets(
    'Sidebar blank-area taps & 自定义 keep sidebar open with tactile pressure; scrim tap outside closes it',
    (WidgetTester tester) async {
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();

      // Send a message so conversation history populates.
      await tester.enterText(find.byType(TextField), '今天天气真好');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pumpAndSettle();

      // Open liquid-droplet sidebar from top-left Liquid Glass button.
      await tester.tap(find.byKey(LunaHomePage.topSidebarButtonKey));
      await tester.pumpAndSettle();

      // Strictly required sidebar IA: Luna wordmark, 自定义, 人设, history item, 聊天 pill, icon-only settings gear.
      expect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
        findsOneWidget,
      );
      expect(_glyph(const LunaGlyph.wordmark()), findsOneWidget);
      expect(
        find.byKey(LunaLiquidSidebarOverlay.customizeItemKey),
        findsOneWidget,
      );
      expect(
        find.byKey(LunaLiquidSidebarOverlay.personaItemKey),
        findsOneWidget,
      );
      expect(find.text('自定义'), findsOneWidget);
      expect(find.text('人设'), findsOneWidget);
      expect(
        find.descendant(
          of: find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
          matching: find.text('今天天气真好'),
        ),
        findsOneWidget,
      );
      expect(
        find.byKey(LunaLiquidSidebarOverlay.newChatPillKey),
        findsOneWidget,
      );
      expect(find.text('聊天'), findsOneWidget);
      expect(
        find.byKey(LunaLiquidSidebarOverlay.settingsItemKey),
        findsOneWidget,
      );
      expect(find.text('设置'), findsNothing);
      expect(_glyph(const LunaGlyph.settingsGear()), findsOneWidget);
      expect(find.bySemanticsLabel('设置'), findsOneWidget);
      final Rect chatPillRect = tester.getRect(
        find.byKey(LunaLiquidSidebarOverlay.newChatPillKey),
      );
      final Rect settingsRect = tester.getRect(
        find.byKey(LunaLiquidSidebarOverlay.settingsItemKey),
      );
      expect(settingsRect.width, closeTo(48.0, 0.5));
      expect(settingsRect.height, closeTo(48.0, 0.5));
      expect(settingsRect.left, greaterThan(chatPillRect.right));
      expect(settingsRect.center.dy, closeTo(chatPillRect.center.dy, 2.0));
      expect(find.byIcon(Icons.search), findsNothing);
      expect(find.byIcon(Icons.mic), findsNothing);
      expect(find.byType(CircleAvatar), findsNothing);

      final Rect panelRect = tester.getRect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
      );
      final Size screenSize =
          tester.view.physicalSize / tester.view.devicePixelRatio;
      final double drawerWidth = math.min(screenSize.width * 0.785, 340.0);
      expect(panelRect.width, moreOrLessEquals(drawerWidth, epsilon: 1.0));

      // Blank vertical zone safely below the single history item & above `聊天` pill.
      final double blankY = panelRect.height * 0.55;

      // 1. Tapping left, center, AND right blank areas INSIDE 0..drawerWidth must NOT close sidebar.
      for (final double blankX in <double>[
        20.0,
        drawerWidth * 0.50,
        drawerWidth - 10.0,
      ]) {
        await tester.tapAt(Offset(blankX, blankY));
        await tester.pumpAndSettle();
        expect(
          find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
          findsOneWidget,
          reason: 'Tapping blank space at x=$blankX must keep sidebar open',
        );
      }

      // 2. Pressing & holding blank space triggers tactile liquid cushion compression,
      //    and releasing rebounds smoothly without closing.
      final Finder cushionTransformFinder = find.descendant(
        of: find.byType(LunaLiquidSidebarOverlay),
        matching: find.byWidgetPredicate(
          (Widget w) =>
              w is Transform &&
              w.alignment is Alignment &&
              (w.alignment as Alignment).x == -1.0,
        ),
      );
      expect(cushionTransformFinder, findsOneWidget);
      final Transform restingCushion = tester.widget<Transform>(
        cushionTransformFinder,
      );
      expect(
        restingCushion.transform.getMaxScaleOnAxis(),
        closeTo(1.0, 0.0001),
      );

      final TestGesture press = await tester.startGesture(
        Offset(drawerWidth - 14.0, blankY),
      );
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 160));
      final Transform pressedCushion = tester.widget<Transform>(
        cushionTransformFinder,
      );
      // Horizontal compression (sx < 1.0) during blank-area press.
      expect(pressedCushion.transform.storage[0], lessThan(0.995));
      expect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
        findsOneWidget,
      );

      await press.up();
      await tester.pumpAndSettle();
      final Transform reboundedCushion = tester.widget<Transform>(
        cushionTransformFinder,
      );
      expect(
        reboundedCushion.transform.getMaxScaleOnAxis(),
        closeTo(1.0, 0.001),
      );
      expect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
        findsOneWidget,
      );

      // 3. Tapping `自定义` and `设置` open dedicated fullscreen OLED Liquid Glass screens
      //    and popping returns cleanly to the open sidebar.
      await tester.tap(find.byKey(LunaLiquidSidebarOverlay.customizeItemKey));
      await tester.pumpAndSettle();
      expect(find.byKey(CustomizeScreen.screenKey), findsOneWidget);
      await tester.tap(find.byKey(CustomizeScreen.backButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(CustomizeScreen.screenKey), findsNothing);
      expect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
        findsOneWidget,
      );

      await tester.tap(find.byKey(LunaLiquidSidebarOverlay.settingsItemKey));
      await tester.pumpAndSettle();
      expect(find.byKey(SettingsScreen.screenKey), findsOneWidget);
      await tester.tap(find.byKey(SettingsScreen.backButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(SettingsScreen.screenKey), findsNothing);
      expect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
        findsOneWidget,
      );

      // 3b. Long-pressing a conversation item opens the fluid liquid capsule menu
      //     with 置顶, 重命名, 归档对话, and muted-red 删除对话.
      await tester.longPress(
        find.descendant(
          of: find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
          matching: find.text('今天天气真好'),
        ),
      );
      await tester.pumpAndSettle();
      expect(
        find.byKey(LunaLiquidSidebarOverlay.chatActionMenuKey),
        findsOneWidget,
      );
      expect(find.text('置顶'), findsOneWidget);
      expect(find.text('重命名'), findsOneWidget);
      expect(find.text('归档对话'), findsOneWidget);
      expect(find.text('删除对话'), findsOneWidget);
      await tester.tap(find.text('置顶'));
      await tester.pumpAndSettle();
      expect(
        find.byKey(LunaLiquidSidebarOverlay.chatActionMenuKey),
        findsNothing,
      );
      await tester.pump(const Duration(seconds: 3));
      await tester.pumpAndSettle();

      // 4. Tapping the dark scrim OUTSIDE the sidebar (x > drawerWidth) closes it.
      await tester.tapAt(Offset(drawerWidth + 24.0, blankY));
      await tester.pumpAndSettle();
      expect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
        findsNothing,
      );
    },
  );

  testWidgets(
    'Sidebar swipe-left, history selection, and bottom Sakura Pink 聊天 pill close sidebar',
    (WidgetTester tester) async {
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();

      await tester.enterText(find.byType(TextField), '第一条对话');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pumpAndSettle();

      // Open & swipe left to close.
      await tester.tap(find.byKey(LunaHomePage.topSidebarButtonKey));
      await tester.pumpAndSettle();
      expect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
        findsOneWidget,
      );

      await tester.fling(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
        const Offset(-260.0, 0.0),
        900.0,
      );
      await tester.pumpAndSettle();
      expect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
        findsNothing,
      );

      // Re-open & tap conversation item to close.
      await tester.tap(find.byKey(LunaHomePage.topSidebarButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(
        find.descendant(
          of: find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
          matching: find.text('第一条对话'),
        ),
      );
      await tester.pumpAndSettle();
      expect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
        findsNothing,
      );

      // Re-open, enter draft text on reopen check? Let's tap `聊天` pill to start new chat & close.
      await tester.tap(find.byKey(LunaHomePage.topSidebarButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(LunaLiquidSidebarOverlay.newChatPillKey));
      await tester.pumpAndSettle();
      expect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
        findsNothing,
      );
    },
  );

  testWidgets(
    'Photo attachment 3-row composer supports attaching, removing individual photos, sending, and new-chat reset',
    (WidgetTester tester) async {
      LunaOutgoingMessage? sent;
      int pickCalls = 0;

      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: Scaffold(
            backgroundColor: LunaColors.pureBlack,
            body: Align(
              alignment: Alignment.bottomCenter,
              child: LiquidGlassInputBar(
                onSend: (LunaOutgoingMessage msg) => sent = msg,
                onPhotoPickRequested: () async {
                  pickCalls++;
                  return LunaPickedPhoto(
                    path: '/tmp/sample_$pickCalls.jpg',
                    name: 'sample_$pickCalls.jpg',
                  );
                },
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Attach first photo -> expands into 3-row composer strip.
      await tester.tap(find.byKey(LiquidGlassInputBar.plusButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(LiquidGlassInputBar.photoActionKey));
      await tester.pumpAndSettle();

      expect(pickCalls, 1);
      expect(find.byKey(LiquidGlassInputBar.photoStripKey), findsOneWidget);
      expect(find.bySemanticsLabel('移除照片'), findsOneWidget);

      // Attach second photo -> two dismiss buttons in strip.
      await tester.tap(find.byKey(LiquidGlassInputBar.plusButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(LiquidGlassInputBar.photoActionKey));
      await tester.pumpAndSettle();

      expect(pickCalls, 2);
      expect(find.bySemanticsLabel('移除照片'), findsNWidgets(2));

      // Remove first photo -> 1 remains in strip.
      await tester.tap(find.bySemanticsLabel('移除照片').first);
      await tester.pumpAndSettle();
      expect(find.byKey(LiquidGlassInputBar.photoStripKey), findsOneWidget);
      expect(find.bySemanticsLabel('移除照片'), findsOneWidget);

      // Send remaining photo + text.
      await tester.enterText(find.byType(TextField), '你好 Luna');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pumpAndSettle();

      expect(sent, isNotNull);
      expect(sent!.text, '你好 Luna');
      expect(sent!.photo?.name, 'sample_2.jpg');
      expect(sent!.photos.length, 1);
      expect(find.text('你好 Luna'), findsNothing);
      expect(find.byKey(LiquidGlassInputBar.photoStripKey), findsNothing);
    },
  );

  testWidgets(
    'System Back (PopScope) closes open sidebar or photo mini-capsule instead of popping home route',
    (WidgetTester tester) async {
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();

      final Finder popScopeFinder = find.byWidgetPredicate(
        (Widget w) => w is PopScope,
      );
      expect(popScopeFinder, findsOneWidget);
      expect(tester.widget<PopScope<Object?>>(popScopeFinder).canPop, isTrue);

      // 1. Open sidebar -> PopScope intercepts Back and closes sidebar without popping home.
      await tester.tap(find.byKey(LunaHomePage.topSidebarButtonKey));
      await tester.pumpAndSettle();
      expect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
        findsOneWidget,
      );
      expect(tester.widget<PopScope<Object?>>(popScopeFinder).canPop, isFalse);

      final NavigatorState nav = tester.state<NavigatorState>(
        find.byType(Navigator),
      );
      // `maybePop()` returns true because PopScope consumes the Back event instead of bubbling to exit.
      final bool handledSidebarBack = await nav.maybePop();
      expect(handledSidebarBack, isTrue);
      await tester.pumpAndSettle();

      expect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
        findsNothing,
      );
      expect(find.byType(LunaHomePage), findsOneWidget);
      expect(tester.widget<PopScope<Object?>>(popScopeFinder).canPop, isTrue);

      // 2. Open `+ -> 照片` mini-capsule -> Back closes mini-capsule without popping home.
      await tester.tap(find.byKey(LiquidGlassInputBar.plusButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(LiquidGlassInputBar.photoActionKey), findsOneWidget);
      expect(tester.widget<PopScope<Object?>>(popScopeFinder).canPop, isFalse);

      final bool handledMenuBack = await nav.maybePop();
      expect(handledMenuBack, isTrue);
      await tester.pumpAndSettle();

      expect(find.byKey(LiquidGlassInputBar.photoActionKey), findsNothing);
      expect(find.byType(LunaHomePage), findsOneWidget);
      expect(tester.widget<PopScope<Object?>>(popScopeFinder).canPop, isTrue);
    },
  );

  testWidgets(
    'Chat feed renders the default purple user and dark gray AI capsules',
    (WidgetTester tester) async {
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();

      expect(find.byKey(LunaChatFeed.feedListKey), findsOneWidget);
      expect(_findUserBubbles(), findsNothing);
      expect(_findAiBubbles(), findsNothing);

      await tester.enterText(find.byType(TextField), '你好 Luna');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 120));

      // The user capsule emerges immediately on the right.
      expect(_findUserBubbles(), findsOneWidget);
      expect(_findAiBubbles(), findsNothing);

      final Container userContainer = tester.widget<Container>(
        _findUserBubbles(),
      );
      final BoxDecoration userDecoration =
          userContainer.decoration! as BoxDecoration;
      expect(userDecoration.color, const Color(0xFF57388B));
      expect(userDecoration.boxShadow, isNull);
      expect(userDecoration.borderRadius, BorderRadius.circular(22.0));

      final Align userAlign = tester.widget<Align>(
        find
            .ancestor(of: _findUserBubbles(), matching: find.byType(Align))
            .first,
      );
      expect(userAlign.alignment, Alignment.centerRight);

      final Text userText = tester.widget<Text>(
        find.descendant(of: _findUserBubbles(), matching: find.text('你好 Luna')),
      );
      expect(userText.style?.color, LunaColors.pureWhite);

      // Before 520ms, AI reply has not appeared yet.
      await tester.pump(const Duration(milliseconds: 250));
      expect(_findAiBubbles(), findsNothing);

      // After ~600ms total, the AI reply arrives on the left.
      await tester.pump(const Duration(milliseconds: 300));
      await tester.pumpAndSettle();

      expect(_findUserBubbles(), findsOneWidget);
      expect(_findAiBubbles(), findsOneWidget);

      final Container aiContainer = tester.widget<Container>(_findAiBubbles());
      final BoxDecoration aiDecoration =
          aiContainer.decoration! as BoxDecoration;
      expect(aiDecoration.color, const Color(0xFF2C2C30));
      expect(aiDecoration.boxShadow, isNull);
      expect(aiDecoration.borderRadius, BorderRadius.circular(22.0));
      final Border aiBorder = aiDecoration.border! as Border;
      expect(aiBorder.top.color, LunaColors.aiBubbleBorder);
      expect(aiBorder.top.width, closeTo(0.6, 0.01));

      final Align aiAlign = tester.widget<Align>(
        find.ancestor(of: _findAiBubbles(), matching: find.byType(Align)).first,
      );
      expect(aiAlign.alignment, Alignment.centerLeft);

      final Text aiText = tester.widget<Text>(
        find.descendant(of: _findAiBubbles(), matching: find.byType(Text)),
      );
      expect(aiText.data, '在的呀，今天想聊点什么？');
      expect(aiText.style?.color, LunaColors.pureWhite);
      expect(aiText.textWidthBasis, TextWidthBasis.longestLine);
    },
  );

  testWidgets(
    'New Chat and conversation switching cancel pending AI reply timers without leaking replies',
    (WidgetTester tester) async {
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();

      // 1. Send message then hit New Chat before the 520ms reply timer fires.
      await tester.enterText(find.byType(TextField), '待取消消息');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 200));
      expect(_findUserBubbles(), findsOneWidget);
      expect(_findAiBubbles(), findsNothing);

      await tester.tap(find.byKey(LunaHomePage.topNewChatButtonKey));
      await tester.pump(const Duration(milliseconds: 700));
      await tester.pumpAndSettle();

      // Fresh chat stays clean; cancelled timer never leaked an AI reply.
      expect(_findUserBubbles(), findsNothing);
      expect(_findAiBubbles(), findsNothing);

      // Switch back to '待取消消息' and confirm it still has only the user message.
      await tester.tap(find.byKey(LunaHomePage.topSidebarButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(
        find.descendant(
          of: find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
          matching: find.text('待取消消息'),
        ),
      );
      await tester.pumpAndSettle();
      expect(_findUserBubbles(), findsOneWidget);
      expect(_findAiBubbles(), findsNothing);

      // 2. Start a settled conversation ('第一段会话'), then start a second and switch back mid-timer.
      await tester.tap(find.byKey(LunaHomePage.topNewChatButtonKey));
      await tester.pumpAndSettle();

      await tester.enterText(find.byType(TextField), '第一段会话');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pump(const Duration(milliseconds: 600));
      await tester.pumpAndSettle();
      expect(_findUserBubbles(), findsOneWidget);
      expect(_findAiBubbles(), findsOneWidget);

      await tester.tap(find.byKey(LunaHomePage.topNewChatButtonKey));
      await tester.pumpAndSettle();
      expect(_findUserBubbles(), findsNothing);
      expect(_findAiBubbles(), findsNothing);

      await tester.enterText(find.byType(TextField), '第二段会话');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 100));
      expect(_findUserBubbles(), findsOneWidget);
      expect(_findAiBubbles(), findsNothing);

      // Switch to '第一段会话' while '第二段会话' reply timer is still pending (<520ms).
      await tester.tap(find.byKey(LunaHomePage.topSidebarButtonKey));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 150));
      await tester.tap(
        find.descendant(
          of: find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
          matching: find.text('第一段会话'),
        ),
      );
      await tester.pump(const Duration(milliseconds: 700));
      await tester.pumpAndSettle();

      // '第一段会话' retains exactly its 1 user + 1 AI bubble, with no leaked reply.
      expect(_findUserBubbles(), findsOneWidget);
      expect(_findAiBubbles(), findsOneWidget);
      expect(find.text('第一段会话'), findsOneWidget);
      expect(find.text('第二段会话'), findsNothing);

      // Switch back to '第二段会话' and verify its timer was cancelled cleanly.
      await tester.tap(find.byKey(LunaHomePage.topSidebarButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(
        find.descendant(
          of: find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
          matching: find.text('第二段会话'),
        ),
      );
      await tester.pumpAndSettle();
      expect(_findUserBubbles(), findsOneWidget);
      expect(_findAiBubbles(), findsNothing);
    },
  );

  testWidgets('Sending a photo message renders cleanly in the feed', (
    WidgetTester tester,
  ) async {
    final Directory tempDir = Directory.systemTemp.createTempSync(
      'luna_photo_test_',
    );
    LunaChatStorage.storageDirOverride = tempDir.path;
    final File photoFile = File(
      '${tempDir.path}${Platform.pathSeparator}sample.png',
    )..writeAsBytesSync(_kOnePixelPng);
    const MethodChannel mediaChannel = MethodChannel('com.luna.luna/media');

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(mediaChannel, (MethodCall call) async {
          if (call.method == 'pickPhoto') {
            return <String, String>{
              'path': photoFile.path,
              'name': 'sample.png',
            };
          }
          return null;
        });
    addTearDown(() {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(mediaChannel, null);
      LunaChatStorage.resetForTest();
      if (tempDir.existsSync()) {
        tempDir.deleteSync(recursive: true);
      }
    });

    await tester.pumpWidget(const LunaApp());
    await waitForComposer(tester);
    await tester.pumpAndSettle();

    // 1. Photo + caption message.
    await tester.tap(find.byKey(LiquidGlassInputBar.plusButtonKey));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(LiquidGlassInputBar.photoActionKey));
    await pumpUntilIo(
      tester,
      () => find.byKey(LiquidGlassInputBar.photoStripKey).evaluate().isNotEmpty,
    );
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), '看看这张图');
    await tester.pump();
    await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
    await tester.pump(const Duration(milliseconds: 600));
    await tester.pumpAndSettle();

    expect(_findUserBubbles(), findsOneWidget);
    expect(_findAiBubbles(), findsOneWidget);
    expect(
      find.descendant(of: _findUserBubbles(), matching: find.byType(Image)),
      findsOneWidget,
    );
    expect(
      find.descendant(of: _findUserBubbles(), matching: find.text('看看这张图')),
      findsOneWidget,
    );
    expect(
      find.descendant(
        of: _findAiBubbles(),
        matching: find.text('看到你发的照片啦，我在这儿听着呢，继续和我说说吧。'),
      ),
      findsOneWidget,
    );

    // 2. Photo-only message without text caption.
    await tester.tap(find.byKey(LiquidGlassInputBar.plusButtonKey));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(LiquidGlassInputBar.photoActionKey));
    await pumpUntilIo(
      tester,
      () => find.byKey(LiquidGlassInputBar.photoStripKey).evaluate().isNotEmpty,
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
    await tester.pump(const Duration(milliseconds: 600));
    await tester.pumpAndSettle();

    expect(_findUserBubbles(), findsNWidgets(2));
    expect(_findAiBubbles(), findsNWidgets(2));
    expect(
      find.descendant(
        of: _findAiBubbles(),
        matching: find.text('收到这张照片啦，画面很有质感，想让我帮你看看什么？'),
      ),
      findsOneWidget,
    );
    await tester.pumpWidget(const SizedBox.shrink());
    await readDurableDrafts(tester);
  });

  testWidgets(
    'Chat feed orders messages top-down starting below top header and supports scrolling on long chats',
    (WidgetTester tester) async {
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();

      final Size screenSize =
          tester.view.physicalSize / tester.view.devicePixelRatio;
      final Rect headerCapsuleRect = tester.getRect(
        find.byKey(LunaHomePage.topCenterCapsuleKey),
      );

      // 1. Send first message and wait for AI reply.
      await tester.enterText(find.byType(TextField), 'First message at top');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pump(const Duration(milliseconds: 600));
      await tester.pumpAndSettle();

      // 2. Send second message and wait for AI reply.
      await tester.enterText(find.byType(TextField), 'Second message below');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pump(const Duration(milliseconds: 600));
      await tester.pumpAndSettle();

      expect(_findUserBubbles(), findsNWidgets(2));
      expect(_findAiBubbles(), findsNWidgets(2));

      final Rect msg1Rect = tester.getRect(find.text('First message at top'));
      final Rect msg2Rect = tester.getRect(find.text('Second message below'));
      final Rect ai1Rect = tester.getRect(_findAiBubbles().at(0));
      final Rect ai2Rect = tester.getRect(_findAiBubbles().at(1));

      // First message must start in the upper half right below the top header (NOT pinned at bottom).
      expect(msg1Rect.top, greaterThan(headerCapsuleRect.bottom));
      expect(msg1Rect.top, lessThan(screenSize.height * 0.35));

      // Subsequent bubbles stack downward monotonically.
      expect(ai1Rect.top, greaterThan(msg1Rect.bottom));
      expect(msg2Rect.top, greaterThan(ai1Rect.bottom));
      expect(ai2Rect.top, greaterThan(msg2Rect.bottom));

      // 3. Fill feed past viewport height and confirm scroll & settle remain clean.
      for (int i = 3; i <= 7; i++) {
        await tester.enterText(find.byType(TextField), 'Long chat message $i');
        await tester.pump();
        await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
        await tester.pump(const Duration(milliseconds: 600));
        await tester.pumpAndSettle();
      }

      final ScrollableState scrollable = tester.state<ScrollableState>(
        find.descendant(
          of: find.byKey(LunaChatFeed.feedListKey),
          matching: find.byType(Scrollable),
        ),
      );
      expect(scrollable.position.maxScrollExtent, greaterThan(0.0));

      // Drag feed down (scroll toward older messages) and settle cleanly.
      await tester.drag(
        find.byKey(LunaChatFeed.feedListKey),
        const Offset(0.0, 200.0),
      );
      await tester.pumpAndSettle();

      // 4. Multi-line short message wraps snugly via TextWidthBasis.longestLine (no huge right gap).
      await tester.enterText(find.byType(TextField), 'Hi\nLuna');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pump(const Duration(milliseconds: 600));
      await tester.pumpAndSettle();

      final Finder snugBubble = _findUserBubbles().last;
      final Text snugText = tester.widget<Text>(
        find.descendant(of: snugBubble, matching: find.byType(Text)),
      );
      expect(snugText.textWidthBasis, TextWidthBasis.longestLine);
      final Rect snugBubbleRect = tester.getRect(snugBubble);
      expect(snugBubbleRect.width, lessThan(screenSize.width * 0.35));
    },
  );

  testWidgets(
    'Customize fullscreen screen renders pure-black Liquid Glass IA with varied rim angles, HTTPS validation, vault save, and manual model catalog',
    (WidgetTester tester) async {
      String? storedKeySet;
      const MethodChannel vaultChannel = MethodChannel('com.luna.luna/vault');
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(vaultChannel, (MethodCall call) async {
            switch (call.method) {
              case 'saveApiKeySet':
                storedKeySet = (call.arguments as Map)['secret'] as String;
                return true;
              case 'loadApiKeySet':
                return storedKeySet == null
                    ? const <String, Object>{}
                    : {'version': 3, 'value': storedKeySet!};
              default:
                return null;
            }
          });
      addTearDown(() {
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
            .setMockMethodCallHandler(vaultChannel, null);
      });

      await tester.pumpWidget(
        MaterialApp(theme: buildLunaTheme(), home: const CustomizeScreen()),
      );
      await tester.pumpAndSettle();

      // Pure black OLED canvas + 2-island Customize hub (`文本模型` & `生图模型`).
      final Scaffold hubScaffold = tester.widget<Scaffold>(
        find.byKey(CustomizeScreen.screenKey),
      );
      expect(hubScaffold.backgroundColor, LunaColors.pureBlack);
      expect(find.text('自定义'), findsOneWidget);
      expect(find.text('文本模型'), findsOneWidget);
      expect(find.text('生图模型'), findsOneWidget);

      // Enter `文本模型` and confirm exact untouched text-model layout & controls.
      await tester.tap(find.byKey(CustomizeScreen.textModelEntryKey));
      await tester.pumpAndSettle();

      final Scaffold scaffold = tester.widget<Scaffold>(
        find.byKey(CustomizeScreen.textScreenKey),
      );
      expect(scaffold.backgroundColor, LunaColors.pureBlack);
      expect(find.text('文本模型'), findsOneWidget);
      expect(find.text('API 协议'), findsOneWidget);
      expect(find.text('API 地址'), findsOneWidget);
      expect(find.text('API 密钥'), findsOneWidget);
      expect(find.text('选择主模型'), findsOneWidget);
      expect(find.text('模型目录'), findsOneWidget);

      // Switching protocol updates default base URL automatically.
      await tester.tap(find.text('Anthropic'));
      await tester.pumpAndSettle();
      final TextField baseUrlField = tester.widget<TextField>(
        find.byKey(CustomizeScreen.baseUrlFieldKey),
      );
      expect(baseUrlField.controller?.text, 'https://api.anthropic.com/v1');

      // Entering public plaintext http:// triggers strict TLS validation warning.
      await tester.enterText(
        find.byKey(CustomizeScreen.baseUrlFieldKey),
        'http://api.example.com/v1',
      );
      await tester.pumpAndSettle();
      expect(find.textContaining('必须使用 HTTPS'), findsOneWidget);

      // Restore valid HTTPS URL, enter API key, and save to Android Keystore vault.
      await tester.enterText(
        find.byKey(CustomizeScreen.baseUrlFieldKey),
        'https://api.anthropic.com/v1',
      );
      final keyIsland = find.byKey(LunaModelKeyIsland.toggleKey);
      await tester.tap(keyIsland);
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(CustomizeScreen.apiKeyFieldKey),
        'sk-ant-api03-testkey9988',
      );
      await tester.pump();
      await tester.tap(find.byKey(CustomizeScreen.saveButtonKey));
      await tester.pumpAndSettle();

      expect(jsonDecode(storedKeySet!), {
        'keys': ['sk-ant-api03-testkey9988'],
        'active': 0,
      });
      await tester.enterText(
        find.byKey(CustomizeScreen.apiKeyFieldKey),
        'sk-test-second7823',
      );
      await tester.pump();
      await tester.tap(find.byKey(LunaModelKeyIsland.saveKey));
      await tester.pumpAndSettle();
      expect(find.text('sk-t••••••7823'), findsOneWidget);
      expect(find.text('sk-test-second7823'), findsNothing);
      await tester.tap(keyIsland);
      await tester.pumpAndSettle();
      await tester.tap(find.text('sk-ant-••••••9988'));
      await tester.pumpAndSettle();
      expect(find.text('sk-ant-••••••9988'), findsOneWidget);
      expect(jsonDecode(storedKeySet!)['active'], 0);
      expect(LunaRustBridge.providerConfig.value.primaryModel, isEmpty);
      expect(
        LunaRustBridge.providerConfig.value.baseUrl,
        'https://api.anthropic.com/v1',
      );

      // Tapping `选择主模型` smoothly flows out a fluid liquid droplet capsule
      // (zero full-screen manual-ID modal).
      _expectWhiteSparkle(tester, CustomizeScreen.primaryModelRowKey);
      await tester.tap(find.byKey(CustomizeScreen.primaryModelRowKey));
      await tester.pumpAndSettle();
      expect(find.byKey(CustomizeScreen.dropletCapsuleKey), findsOneWidget);
      expect(find.byKey(CustomizeScreen.dropletEmptyFetchKey), findsOneWidget);
      expect(find.text('先获取模型'), findsOneWidget);

      // Switching to `模型目录` morphs the droplet cleanly into catalog mode.
      await tester.tap(find.byKey(CustomizeScreen.modelCatalogRowKey));
      await tester.pumpAndSettle();
      expect(find.text('获取模型列表'), findsOneWidget);

      // Tapping `模型目录` again melts the droplet smoothly back into the card.
      await tester.tap(find.byKey(CustomizeScreen.modelCatalogRowKey));
      await tester.pumpAndSettle();
      expect(find.byKey(CustomizeScreen.dropletCapsuleKey), findsNothing);

      // Scroll to verify 上下文长度 presets (no 2M), 思考强度 (off..max), automatic 80% 上下文阈值 coupling,
      // varied rim angles, and action capsules (`获取模型` & `测试连接`).
      expect(find.text('思考强度'), findsOneWidget);
      expect(find.text('off'), findsWidgets);
      expect(find.text('xhigh'), findsOneWidget);
      expect(find.text('max'), findsOneWidget);
      await tester.tap(find.text('high'));
      await tester.pumpAndSettle();

      await tester.scrollUntilVisible(
        find.text('获取模型'),
        220.0,
        scrollable: find.byType(Scrollable).first,
      );
      expect(find.text('上下文长度'), findsOneWidget);
      expect(find.text('上下文阈值'), findsOneWidget);
      expect(find.text('1M'), findsOneWidget);
      expect(find.text('2M'), findsNothing);
      expect(find.text('获取模型'), findsOneWidget);
      expect(find.text('测试连接'), findsOneWidget);

      final Set<double> rimAngles = tester
          .widgetList<LiquidGlassCard>(find.byType(LiquidGlassCard))
          .map((LiquidGlassCard c) => c.rimAngleRad)
          .toSet();
      expect(rimAngles.length, greaterThanOrEqualTo(3));

      await tester.tap(find.text('512K'));
      await tester.pumpAndSettle();
      final TextField thresholdField = tester.widget<TextField>(
        find.byKey(CustomizeScreen.contextThresholdFieldKey),
      );
      expect(thresholdField.controller?.text, '419430');
      expect(find.text('80%'), findsOneWidget);

      // Let the spring-buoyant toast auto-dismiss cleanly before test completes.
      await tester.pump(const Duration(seconds: 3));
      await tester.pumpAndSettle();
    },
  );

  testWidgets('Text model selection check follows the accent color', (
    WidgetTester tester,
  ) async {
    final previousProvider = LunaRustBridge.providerConfig.value;
    final previousAppearance = LunaRustBridge.appearanceConfig.value;
    addTearDown(() {
      LunaRustBridge.providerConfig.value = previousProvider;
      LunaRustBridge.appearanceConfig.value = previousAppearance;
    });
    LunaRustBridge.providerConfig.value = const ProviderConfigDto(
      protocol: ApiProtocol.openAiCompatible,
      baseUrl: 'https://api.example.com/v1',
      primaryModel: 'fixture-model',
      models: [
        ModelCatalogEntry(
          id: 'fixture-model',
          displayName: 'Fixture model',
          ownedBy: '',
          isManual: true,
        ),
      ],
      hasApiKey: false,
      apiKeyPreview: '',
      contextLength: 262144,
      contextThreshold: 209715,
      reasoningEffort: ReasoningEffort.off,
    );
    LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance;

    await tester.pumpWidget(
      MaterialApp(theme: buildLunaTheme(), home: const CustomizeScreen()),
    );
    await tester.tap(find.byKey(CustomizeScreen.textModelEntryKey));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(CustomizeScreen.primaryModelRowKey));
    await tester.pumpAndSettle();

    final check = find.descendant(
      of: find.byKey(CustomizeScreen.dropletCapsuleKey),
      matching: _glyph(const LunaGlyph.check()),
    );
    expect(tester.widget<LunaGlyph>(check).color, LunaColors.sakuraPink);

    LunaRustBridge.appearanceConfig.value = AppearanceConfigDto(
      presetId: lunaDefaultAppearance.presetId,
      accentColor: 0xFF5BB8FF,
      chatBgColor: lunaDefaultAppearance.chatBgColor,
      chatBgImagePath: '',
      settingsBgColor: lunaDefaultAppearance.settingsBgColor,
      settingsBgImagePath: '',
      userBubbleColor: lunaDefaultAppearance.userBubbleColor,
      aiBubbleColor: lunaDefaultAppearance.aiBubbleColor,
    );
    await tester.pump();

    expect(tester.widget<LunaGlyph>(check).color, const Color(0xFF5BB8FF));
  });

  testWidgets(
    'Settings fullscreen screen renders Customize+Persona shared island, Appearance bar, pure-white icons, and pushes Persona & Appearance smoothly',
    (WidgetTester tester) async {
      addTearDown(() {
        LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance;
      });

      await tester.pumpWidget(
        MaterialApp(theme: buildLunaTheme(), home: const SettingsScreen()),
      );
      await tester.pumpAndSettle();

      final Scaffold scaffold = tester.widget<Scaffold>(
        find.byKey(SettingsScreen.screenKey),
      );
      expect(scaffold.backgroundColor, LunaColors.pureBlack);
      expect(find.text('设置'), findsOneWidget);
      expect(find.text('自定义'), findsOneWidget);
      expect(find.text('人设'), findsOneWidget);
      expect(find.text('沉浸模式'), findsOneWidget);
      expect(find.text('当前人设'), findsOneWidget);
      expect(find.text('外观'), findsOneWidget);
      expect(find.text('关于 Luna'), findsOneWidget);
      _expectWhiteSparkle(tester, SettingsScreen.currentPersonaKey);

      // Verify Settings `自定义` glyph is pure white matching sidebar.
      final LunaGlyph customizeIcon = tester.widget<LunaGlyph>(
        _glyph(const LunaGlyph.customize()),
      );
      expect(customizeIcon.color, LunaColors.pureWhite);

      // Open Persona screen, confirm unified 当前人设 selector & no 开场白, save name, and pop back.
      await tester.tap(find.byKey(SettingsScreen.personaEntryKey));
      await tester.pumpAndSettle();
      expect(find.byKey(PersonaScreen.screenKey), findsOneWidget);
      expect(find.text('当前人设'), findsOneWidget);
      _expectWhiteSparkle(tester, PersonaScreen.currentPersonaKey);
      expect(find.text('开场白'), findsNothing);
      await tester.enterText(find.byKey(PersonaScreen.nameFieldKey), '星野');
      await tester.tap(find.byKey(PersonaScreen.saveButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(PersonaScreen.backButtonKey));
      await tester.pumpAndSettle();
      expect(find.text('星野'), findsWidgets);

      // Verify the bound character, initial settings and enable switch.
      await tester.tap(find.byKey(SettingsScreen.immersiveEntryKey));
      await tester.pumpAndSettle();
      expect(find.byKey(ImmersiveModeScreen.screenKey), findsOneWidget);
      expect(find.text('绑定角色卡'), findsOneWidget);
      expect(find.text('星野'), findsOneWidget);
      expect(find.text('启用沉浸模式'), findsOneWidget);
      expect(find.text('合并发送'), findsOneWidget);
      expect(LunaRustBridge.immersiveConfig.value.enabled, isTrue);
      expect(find.text('每秒 2.0 字'), findsOneWidget);
      final enableSwitch = find.byKey(ImmersiveModeScreen.enableSwitchKey);
      await tester.tap(enableSwitch);
      await tester.pumpAndSettle();
      expect(LunaRustBridge.immersiveConfig.value.enabled, isFalse);
      await tester.tap(enableSwitch);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(ImmersiveModeScreen.backButtonKey));
      await tester.pumpAndSettle();
      expect(find.text('已开启'), findsOneWidget);

      // Open Appearance screen and change the independent accent.
      await tester.tap(find.byKey(SettingsScreen.appearanceEntryKey));
      await tester.pumpAndSettle();
      expect(find.byKey(AppearanceScreen.screenKey), findsOneWidget);
      expect(find.text('全局配色'), findsNothing);
      expect(find.text('强调色'), findsOneWidget);
      expect(find.text('聊天背景'), findsOneWidget);
      expect(find.text('设置背景'), findsOneWidget);

      await tester.tap(find.byKey(const ValueKey('accent_${0xFF5BB8FF}')));
      await tester.pumpAndSettle();
      expect(LunaRustBridge.appearanceConfig.value.accentColor, 0xFF5BB8FF);

      await tester.tap(find.byKey(AppearanceScreen.backButtonKey));
      await tester.pumpAndSettle();

      // Open About sheet and confirm repository and authorship.
      await tester.ensureVisible(find.byKey(SettingsScreen.aboutRowKey));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(SettingsScreen.aboutRowKey));
      await tester.pumpAndSettle();
      expect(find.text('https://github.com/younai666/luna'), findsOneWidget);
      expect(find.text('作者 · younai666'), findsOneWidget);
      await tester.tap(find.text('好的'));
      await tester.pumpAndSettle();

      // Jump into Customize hub -> `文本模型` and confirm pure-white checkmark & bolt icons.
      await tester.drag(
        find.byKey(SettingsScreen.screenKey),
        const Offset(0, 550),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(SettingsScreen.customizeEntryKey));
      await tester.pumpAndSettle();
      expect(find.byKey(CustomizeScreen.screenKey), findsOneWidget);
      await tester.tap(find.byKey(CustomizeScreen.textModelEntryKey));
      await tester.pumpAndSettle();
      expect(find.byKey(CustomizeScreen.textScreenKey), findsOneWidget);
      final LunaGlyph saveCheck = tester.widget<LunaGlyph>(
        find.descendant(
          of: find.byKey(CustomizeScreen.saveButtonKey),
          matching: _glyph(const LunaGlyph.check()),
        ),
      );
      expect(saveCheck.color, LunaColors.pureWhite);
      await tester.scrollUntilVisible(
        find.text('测试连接'),
        220.0,
        scrollable: find.byType(Scrollable).first,
      );
      final LunaGlyph boltIcon = tester.widget<LunaGlyph>(
        _glyph(const LunaGlyph.pulseBolt()),
      );
      expect(boltIcon.color, LunaColors.pureWhite);

      await tester.pump(const Duration(seconds: 3));
      await tester.pumpAndSettle();
    },
  );

  testWidgets(
    'Per-character isolated memory vaults and summary screen switch cleanly with droplet selector',
    (WidgetTester tester) async {
      await LunaRustBridge.saveCharacterCardEntry(
        const CharacterCardDto(
          id: 'card_mem_a',
          name: '小星',
          remarkName: '',
          description: '温柔猫娘',
          characterSetting: '温柔粘人',
          openingStatement: '',
          chatStyle: '',
          advancedPrompt: '',
          marks: '',
          isDefault: false,
        ),
        setActive: true,
      );
      await LunaRustBridge.saveMemoryEntry(
        cardId: 'card_mem_a',
        content: '最爱樱花拿铁，对花生严重过敏',
        importance: 5,
        pinned: true,
      );

      await LunaRustBridge.saveCharacterCardEntry(
        const CharacterCardDto(
          id: 'card_mem_b',
          name: '凛月',
          remarkName: '',
          description: '冷峻剑客',
          characterSetting: '言简意赅',
          openingStatement: '',
          chatStyle: '',
          advancedPrompt: '',
          marks: '',
          isDefault: false,
        ),
        setActive: true,
      );
      await LunaRustBridge.saveMemoryEntry(
        cardId: 'card_mem_b',
        content: '月圆之夜在竹林相见',
        importance: 5,
        pinned: false,
      );

      await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
      await tester.pumpAndSettle();

      expect(find.text('记忆摘要'), findsOneWidget);
      expect(find.textContaining('月圆之夜在竹林相见'), findsWidgets);
      expect(find.textContaining('樱花拿铁'), findsNothing);
      _expectWhiteSparkle(tester, LunaCurrentPersonaDropletBar.defaultBarKey);

      // Open fluid droplet selector and switch to 小星 — retraction & memory switch stay isolated.
      await tester.tap(find.byKey(LunaCurrentPersonaDropletBar.defaultBarKey));
      await tester.pumpAndSettle();
      await tester.tap(
        find.descendant(
          of: find.byKey(LunaCurrentPersonaDropletBar.dropletListKey),
          matching: find.text('小星'),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.textContaining('樱花拿铁'), findsWidgets);
      expect(find.textContaining('月圆之夜'), findsNothing);
    },
  );

  testWidgets(
    'Top Liquid Glass status pill displays remarkName, stretches smoothly to 对方正在输入 while typing, and contracts back',
    (WidgetTester tester) async {
      await LunaRustBridge.saveCharacterCardEntry(
        const CharacterCardDto(
          id: 'luna_default',
          name: 'Luna',
          remarkName: '小月亮',
          description: '温柔陪伴者',
          characterSetting: '',
          openingStatement: '',
          chatStyle: '',
          advancedPrompt: '',
          marks: '',
          isDefault: true,
        ),
        setActive: true,
      );

      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();

      // At rest, pill displays remarkName (`小月亮`).
      expect(
        find.descendant(
          of: find.byKey(LunaHomePage.topCenterCapsuleKey),
          matching: find.text('小月亮'),
        ),
        findsOneWidget,
      );
      final double restingWidth = tester
          .getSize(find.byKey(LunaHomePage.topCenterCapsuleKey))
          .width;

      // Send a message -> pill fluidly widens into `对方正在输入`.
      await tester.enterText(find.byType(TextField), '晚安呀');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pump();
      final pill = find.byKey(LunaHomePage.topCenterCapsuleKey);
      final name = find.descendant(of: pill, matching: find.text('小月亮'));
      final typing = find.descendant(of: pill, matching: find.text('对方正在输入'));
      for (int frame = 0; frame < 31; frame++) {
        await tester.pump(const Duration(milliseconds: 16));
        expect(
          name.evaluate().isNotEmpty && typing.evaluate().isNotEmpty,
          isFalse,
        );
      }
      expect(typing, findsOneWidget);
      final double typingWidth = tester
          .getSize(find.byKey(LunaHomePage.topCenterCapsuleKey))
          .width;
      expect(typingWidth, greaterThan(restingWidth + 30.0));

      // After AI reply settles, pill smoothly contracts back to `小月亮`.
      await tester.pump(const Duration(seconds: 2));
      await tester.pumpAndSettle();
      expect(
        find.descendant(
          of: find.byKey(LunaHomePage.topCenterCapsuleKey),
          matching: find.text('小月亮'),
        ),
        findsOneWidget,
      );
      final double contractedWidth = tester
          .getSize(find.byKey(LunaHomePage.topCenterCapsuleKey))
          .width;
      expect(contractedWidth, closeTo(restingWidth, 1.5));
    },
  );

  testWidgets(
    'Sub-page header title morphs in-place into Liquid Glass toast; sidebar suppresses pin toast and elevates archive toast above bottom buttons',
    (WidgetTester tester) async {
      // 1. Sub-page in-place title morph on PersonaScreen save.
      await tester.pumpWidget(const MaterialApp(home: PersonaScreen()));
      await tester.pumpAndSettle();
      expect(find.text('人设'), findsOneWidget);
      expect(
        find.byKey(LunaGlassPageHeader.titleToastCapsuleKey),
        findsNothing,
      );

      await tester.tap(find.byKey(PersonaScreen.saveButtonKey));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 220));
      expect(
        find.byKey(LunaGlassPageHeader.titleToastCapsuleKey),
        findsOneWidget,
      );
      expect(find.text('已保存角色卡'), findsOneWidget);
      expect(
        tester.getCenter(find.text('已保存角色卡')).dx,
        closeTo(
          tester
              .getCenter(find.byKey(LunaGlassPageHeader.titleToastCapsuleKey))
              .dx,
          .1,
        ),
      );

      await tester.pump(const Duration(milliseconds: 2600));
      await tester.pumpAndSettle();
      expect(
        find.byKey(LunaGlassPageHeader.titleToastCapsuleKey),
        findsNothing,
      );
      expect(find.text('人设'), findsOneWidget);

      // 2. Sidebar suppresses redundant pin toast, elevates archive toast above 聊天 pill.
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), '测试侧边栏提示');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pump(const Duration(seconds: 2));
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(LunaHomePage.topSidebarButtonKey));
      await tester.pumpAndSettle();

      // Long-press -> 置顶: zero redundant toast bubble!
      await tester.longPress(
        find.descendant(
          of: find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
          matching: find.text('测试侧边栏提示'),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('置顶'));
      await tester.pump(const Duration(milliseconds: 200));
      expect(find.text('已置顶对话'), findsNothing);
      await tester.pumpAndSettle();

      // Long-press -> 归档对话: elevated inside sidebar blank space above 聊天 pill.
      await tester.longPress(
        find.descendant(
          of: find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
          matching: find.text('测试侧边栏提示'),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('归档对话'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 240));
      expect(find.text('已归档对话'), findsOneWidget);

      final Rect toastRect = tester.getRect(find.text('已归档对话'));
      final Rect newChatRect = tester.getRect(
        find.byKey(LunaLiquidSidebarOverlay.newChatPillKey),
      );
      final Rect sidebarRect = tester.getRect(
        find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
      );
      expect(toastRect.bottom, lessThan(newChatRect.top - 12.0));
      expect(toastRect.right, lessThanOrEqualTo(sidebarRect.right));

      await tester.pump(const Duration(milliseconds: 2600));
      await tester.pumpAndSettle();
    },
  );

  testWidgets(
    'Image model screen renders image protocols, auto..high quality without context card; top pill reacts to tap and typing; chat supports reactions & AI copy capsule',
    (WidgetTester tester) async {
      // 1. Customize Hub -> 生图模型 screen verification.
      await tester.pumpWidget(
        MaterialApp(theme: buildLunaTheme(), home: const CustomizeScreen()),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(CustomizeScreen.imageModelEntryKey));
      await tester.pumpAndSettle();
      expect(find.byKey(ImageModelConfigScreen.screenKey), findsOneWidget);
      _expectWhiteSparkle(tester, ImageModelConfigScreen.primaryModelRowKey);
      expect(find.text('生图协议'), findsOneWidget);
      expect(find.text('OpenAI'), findsOneWidget);
      expect(find.text('Gemini'), findsOneWidget);
      expect(find.text('生图质量'), findsOneWidget);
      expect(find.text('auto'), findsWidgets);
      expect(find.text('low'), findsOneWidget);
      expect(find.text('medium'), findsOneWidget);
      expect(find.text('high'), findsOneWidget);
      expect(find.text('上下文长度'), findsNothing);
      expect(find.text('上下文阈值'), findsNothing);

      // 2. Top MyLuna pill tap feedback + hearts easter egg + adaptive AI status width.
      LunaTopPillStatus pillStatus = LunaTopPillStatus.idle;
      late StateSetter setPillState;
      await tester.pumpWidget(
        MaterialApp(
          key: UniqueKey(),
          theme: buildLunaTheme(),
          home: StatefulBuilder(
            builder: (BuildContext ctx, StateSetter setState) {
              setPillState = setState;
              return Scaffold(
                backgroundColor: LunaColors.pureBlack,
                body: Center(
                  child: LunaTopStatusLiquidPill(
                    key: const Key('test_dynamic_pill'),
                    displayName: 'MyLuna',
                    isTyping: pillStatus != LunaTopPillStatus.idle,
                    status: pillStatus,
                    accentColor: LunaColors.sakuraPink,
                    maxWidth: 264.0,
                    heartEasterEggChance: 1.0,
                  ),
                ),
              );
            },
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('MyLuna'));
      await tester.pump(const Duration(milliseconds: 180));
      await tester.pumpAndSettle();

      setPillState(() => pillStatus = LunaTopPillStatus.typing);
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 450));
      expect(find.text(LunaTopStatusLiquidPill.typingLabel), findsOneWidget);
      expect(find.text('对方正在寻找相册'), findsNothing);

      setPillState(() => pillStatus = LunaTopPillStatus.idle);
      await tester.pumpAndSettle();
      expect(find.text('MyLuna'), findsOneWidget);
      setPillState(() => pillStatus = LunaTopPillStatus.typing);
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 450));
      expect(find.text(LunaTopStatusLiquidPill.typingLabel), findsOneWidget);

      // 3. Emoji reaction badge + draggable handles + widened `复制 | 全选` capsule (zero `已复制` toast).
      String? copiedText;
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(SystemChannels.platform, (
            MethodCall call,
          ) async {
            if (call.method == 'Clipboard.setData') {
              copiedText =
                  (call.arguments as Map<Object?, Object?>)['text'] as String?;
            }
            return null;
          });
      addTearDown(() {
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
            .setMockMethodCallHandler(SystemChannels.platform, null);
      });

      await tester.pumpWidget(
        MaterialApp(
          key: UniqueKey(),
          theme: buildLunaTheme(),
          home: const Scaffold(
            backgroundColor: LunaColors.pureBlack,
            body: LunaChatFeed(
              conversationId: 'c_react',
              messages: <LunaChatMessage>[
                LunaChatMessage(
                  id: 'u1',
                  sender: LunaMessageSender.user,
                  text: '超级喜欢你呀',
                  reactionEmoji: '🥰',
                ),
                LunaChatMessage(
                  id: 'a1',
                  sender: LunaMessageSender.ai,
                  text: '嗯？怎么啦，宝宝。',
                ),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byKey(LunaChatFeed.reactionBadgeKey('u1')), findsOneWidget);
      expect(find.text('🥰'), findsOneWidget);

      await tester.longPress(find.byKey(LunaChatFeed.aiBubbleKey('a1')));
      await tester.pumpAndSettle();
      expect(find.byKey(LunaChatFeed.copyCapsuleKey), findsOneWidget);
      expect(find.byKey(LunaChatFeed.selectAllCapsuleKey), findsOneWidget);
      expect(find.byKey(LunaChatFeed.selectionStartHandleKey), findsOneWidget);
      expect(find.byKey(LunaChatFeed.selectionEndHandleKey), findsOneWidget);
      expect(find.text('复制'), findsOneWidget);
      expect(find.text('全选'), findsOneWidget);

      // Drag end handle slightly, then tap `全选` and `复制` -> copies full text with ZERO `已复制` toast!
      await tester.drag(
        find.byKey(LunaChatFeed.selectionEndHandleKey),
        const Offset(-24.0, 0.0),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(LunaChatFeed.selectAllCapsuleKey));
      await tester.pumpAndSettle();
      expect(find.byKey(LunaChatFeed.copyCapsuleKey), findsOneWidget);

      await tester.tap(find.byKey(LunaChatFeed.copyCapsuleKey));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 200));
      expect(copiedText, '嗯？怎么啦，宝宝。');
      expect(find.text('已复制'), findsNothing);
      await tester.pumpAndSettle();

      // 4. Opening & closing sidebar never remounts LunaChatFeed (no reaction replay).
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();
      final Element feedElementBefore = tester.element(
        find.byType(LunaChatFeed),
      );
      await tester.tap(find.byKey(LunaHomePage.topSidebarButtonKey));
      await tester.pumpAndSettle();
      await tester.tapAt(const Offset(760.0, 300.0));
      await tester.pumpAndSettle();
      final Element feedElementAfter = tester.element(
        find.byType(LunaChatFeed),
      );
      expect(identical(feedElementBefore, feedElementAfter), isTrue);
    },
  );

  test('LunaChatStorage atomically saves, promotes photos to permanent storage, reloads, and completely purges deleted conversation media', () async {
    final Directory tempRoot = Directory.systemTemp.createTempSync(
      'luna_persist_unit_',
    );
    final File srcPhoto = File(
      '${tempRoot.path}${Platform.pathSeparator}picked.png',
    )..writeAsBytesSync(_kOnePixelPng);
    LunaChatStorage.storageDirOverride = tempRoot.path;
    addTearDown(() {
      LunaChatStorage.resetForTest();
      if (tempRoot.existsSync()) {
        tempRoot.deleteSync(recursive: true);
      }
    });

    final List<LunaPickedPhoto> promoted =
        await LunaChatStorage.persistConversationPhotos(
          conversationId: 'chat_1',
          photos: <LunaPickedPhoto>[
            LunaPickedPhoto(path: srcPhoto.path, name: 'picked.png'),
          ],
        );
    expect(promoted.length, 1);
    expect(promoted.first.path, contains('luna_chat_media'));
    expect(File(promoted.first.path).existsSync(), isTrue);

    await LunaChatStorage.save(
      LunaChatHistorySnapshot(
        conversations: const <LunaConversationSummary>[
          LunaConversationSummary(
            id: 'chat_1',
            title: '永久保存的回忆',
            isPinned: true,
          ),
        ],
        messagesByConversation: <String, List<LunaChatMessage>>{
          'chat_1': <LunaChatMessage>[
            LunaChatMessage(
              id: 'msg_1',
              sender: LunaMessageSender.user,
              text: '退出后台也不能丢哦',
              photos: promoted,
              reactionEmoji: '❤️',
            ),
            const LunaChatMessage(
              id: 'msg_2',
              sender: LunaMessageSender.ai,
              text: '放心啦，我都好好收着呢。',
            ),
          ],
        },
        activeConversationId: 'chat_1',
        conversationSeq: 1,
        messageSeq: 2,
      ),
    );
    await LunaChatStorage.flushPending();

    final LunaChatHistorySnapshot? loaded = await LunaChatStorage.load();
    expect(loaded, isNotNull);
    expect(loaded!.conversations.length, 1);
    expect(loaded.conversations.first.title, '永久保存的回忆');
    expect(loaded.conversations.first.isPinned, isTrue);
    expect(loaded.activeConversationId, 'chat_1');
    expect(loaded.messagesByConversation['chat_1']?.length, 2);
    expect(loaded.messagesByConversation['chat_1']?.first.reactionEmoji, '❤️');
    expect(
      loaded.messagesByConversation['chat_1']?.first.photos.first.path,
      promoted.first.path,
    );

    // Complete deletion removes media directory and history record cleanly.
    await LunaChatStorage.deleteConversationMedia(
      'chat_1',
      deletedMessages: loaded.messagesByConversation['chat_1']!,
    );
    expect(File(promoted.first.path).existsSync(), isFalse);
    await LunaChatStorage.save(
      const LunaChatHistorySnapshot(
        conversations: <LunaConversationSummary>[],
        messagesByConversation: <String, List<LunaChatMessage>>{},
        activeConversationId: null,
        conversationSeq: 1,
        messageSeq: 2,
      ),
    );
    await LunaChatStorage.flushPending();
    final LunaChatHistorySnapshot? afterDelete = await LunaChatStorage.load();
    expect(afterDelete, isNotNull);
    expect(afterDelete!.conversations, isEmpty);
    expect(afterDelete.messagesByConversation, isEmpty);
  });

  testWidgets(
    'LunaApp hydrates persisted chat history on cold start and completely deletes on sidebar removal',
    (WidgetTester tester) async {
      final Directory tempRoot = Directory.systemTemp.createTempSync(
        'luna_persist_widget_',
      );
      LunaChatStorage.storageDirOverride = tempRoot.path;
      addTearDown(() {
        LunaChatStorage.resetForTest();
        if (tempRoot.existsSync()) {
          tempRoot.deleteSync(recursive: true);
        }
      });

      // Pre-seed persisted chat history directly on disk (simulating previous session).
      final Directory coreDir = Directory(
        '${tempRoot.path}${Platform.pathSeparator}luna_core',
      )..createSync(recursive: true);
      File('${coreDir.path}${Platform.pathSeparator}chat_history.json')
          .writeAsStringSync('''
{
  "version": 1,
  "activeConversationId": "chat_1",
  "conversationSeq": 1,
  "messageSeq": 2,
  "conversations": [
    {"id": "chat_1", "title": "永久保存的回忆", "isPinned": true, "isArchived": false}
  ],
  "messagesByConversation": {
    "chat_1": [
      {"id": "msg_1", "sender": "user", "text": "退出后台也不能丢哦", "reactionEmoji": "❤️"},
      {"id": "msg_2", "sender": "ai", "text": "放心啦，我都好好收着呢。"}
    ]
  },
  "rollingSummaryByConversation": {},
  "compactedTailStartByConversation": {}
}
''');

      // 1. Cold-boot LunaApp and confirm full restoration!
      await tester.runAsync(() async {
        final loading = LunaChatStorage.load();
        await tester.pumpWidget(LunaApp(key: UniqueKey()));
        await loading;
      });
      await waitForComposer(tester);
      await tester.pumpAndSettle();

      expect(find.text('退出后台也不能丢哦'), findsOneWidget);
      expect(find.text('放心啦，我都好好收着呢。'), findsOneWidget);
      expect(find.text('❤️'), findsOneWidget);

      // 2. Delete conversation from sidebar -> disappears immediately from UI & disk.
      await tester.tap(find.byKey(LunaHomePage.topSidebarButtonKey));
      await tester.pumpAndSettle();
      await tester.longPress(
        find.descendant(
          of: find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
          matching: find.text('永久保存的回忆'),
        ),
      );
      await tester.pumpAndSettle();
      await tester.runAsync(() async {
        await tester.tap(find.text('删除对话'));
        expect(await LunaChatStorage.flushPending(), isTrue);
      });
      await tester.pump(const Duration(milliseconds: 2600));
      await tester.pumpAndSettle();

      expect(find.text('退出后台也不能丢哦'), findsNothing);
      final String diskAfter = File(
        '${coreDir.path}${Platform.pathSeparator}chat_history.json',
      ).readAsStringSync();
      expect(diskAfter, isNot(contains('永久保存的回忆')));
      expect(diskAfter, isNot(contains('退出后台也不能丢哦')));
      expect(
        File('${coreDir.path}${Platform.pathSeparator}chat_history.json.bak')
            .existsSync(),
        isFalse,
      );
    },
  );
}
