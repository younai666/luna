import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart' show RenderParagraph;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:luna/main.dart';
import 'package:luna/luna_chat_screen.dart';
import 'package:luna/luna_home_page.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/appearance_screen.dart';
import 'package:luna/screens/character_memory_screen.dart';
import 'package:luna/screens/customize_screen.dart';
import 'package:luna/screens/image_model_screen.dart';
import 'package:luna/screens/luna_chat_list_screen.dart';
import 'package:luna/screens/model_config_controls.dart';
import 'package:luna/screens/moments_screen.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/screens/role_settings_screen.dart';
import 'package:luna/screens/startup_agreement.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_model_keys.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_composer_drawer.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_floating_navigation_dock.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_model_key_island.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_top_status_pill.dart';

import 'support/luna_test_io.dart';
import 'support/moment_drafts_fixture.dart';
import 'support/private_chat_fixture.dart';

Finder _findUserBubbles() => find.byWidgetPredicate((Widget w) {
  final Key? key = w.key;
  return key is ValueKey<String> && key.value.startsWith('luna_msg_user_');
});

Finder _findAiBubbles() => find.byWidgetPredicate((Widget w) {
  final Key? key = w.key;
  return key is ValueKey<String> && key.value.startsWith('luna_msg_ai_');
});

void _expectWhiteSparkle(WidgetTester tester, Key rowKey) {
  final finder = find.descendant(
    of: find.byKey(rowKey),
    matching: _glyph(const LunaGlyph.catalog()),
  );
  final icon = tester.widget<LunaGlyph>(finder);
  expect(
    icon.color,
    LunaBackdropStyle.glassForegroundOf(tester.element(finder)),
  );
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

Future<void> _finishDemoReply(WidgetTester tester) async {
  await tester.pump(const Duration(milliseconds: 2200));
  await tester.pump(const Duration(seconds: 6));
  await tester.pumpAndSettle();
}

Future<void> _openRoleChat(WidgetTester tester, [String? cardId]) async {
  final target = cardId ?? LunaRustBridge.activeCharacterCard.id;
  await tester.tap(find.byKey(LunaChatListScreen.roleTileKey(target)));
  await tester.pumpAndSettle();
  await waitForComposer(tester);
  await tester.pumpAndSettle();
}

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

  testWidgets('Chinese locale supports chat, nickname and Moments editors', (
    tester,
  ) async {
    tester.platformDispatcher.localesTestValue = const [Locale('zh', 'CN')];
    addTearDown(tester.platformDispatcher.clearLocalesTestValue);
    await tester.pumpWidget(const LunaApp());
    await tester.pumpAndSettle();

    Future<void> tap(Finder target) async {
      await tester.tap(target);
      await tester.pumpAndSettle();
    }

    await _openRoleChat(tester);
    final editor = find.byType(EditableText);
    expect(
      Localizations.localeOf(tester.element(editor)),
      const Locale('zh', 'CN'),
    );
    await tester.enterText(editor, '你好');
    await tester.enterText(editor, '');
    await tap(find.byKey(LunaChatScreen.backButtonKey));
    await tap(find.byKey(LunaHomePage.tabMeKey));
    await tap(find.byKey(SettingsScreen.nicknameKey));
    await tester.enterText(editor, '白茶');
    await tap(find.text('取消'));
    await tap(find.byKey(LunaHomePage.tabMomentsKey));
    final storage = MomentDraftsFixture();
    addTearDown(LunaRustBridge.useMockMemoryApi(storage));
    await tap(find.byTooltip('发布动态'));
    await tap(find.text('发文字'));
    await tester.enterText(editor, '今天晴天');
    expect(find.text('今天晴天'), findsOneWidget);
    await tap(find.text('取消'));
    expect(storage.drafts[(null, null, false)]?.body, '今天晴天');
    expect(editor, findsNothing);
  });

  testWidgets(
    'home background follows all tabs and settings, independently of chat',
    (tester) async {
      final appearance = LunaRustBridge.appearanceConfig;
      final previous = appearance.value;
      addTearDown(() => appearance.value = previous);
      const homeColor = LunaColors.warmIvoryArgb;
      const chatColor = LunaColors.defaultBackgroundArgb;
      final path = File('assets/icon/luna_icon.webp').absolute.path;
      void setHomeWallpaper(String imagePath) {
        appearance.value = previous.copyWith(
          chatBgColor: chatColor,
          chatBgImagePath: '',
          settingsBgColor: homeColor,
          settingsBgImagePath: imagePath,
          customColorMask:
              LunaCustomColorBit.chatBg | LunaCustomColorBit.homeBg,
        );
      }

      Finder wallpaperOn(Key key) => find.descendant(
        of: find.byKey(key),
        matching: find.byWidgetPredicate(
          (widget) => widget is LunaCoverFileImage && widget.path == path,
        ),
      );
      Color? dockColor() => LunaBackdropStyle.solidColorOf(
        tester.element(find.byKey(LunaFloatingNavigationDock.dockKey)),
      );

      setHomeWallpaper('');
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();
      expect(
        LunaBackdropStyle.solidColorOf(
          tester.element(
            find.byKey(
              LunaChatListScreen.roleTileKey(
                LunaRustBridge.activeCharacterCard.id,
              ),
            ),
          ),
        ),
        const Color(homeColor),
      );
      expect(dockColor(), const Color(homeColor));

      setHomeWallpaper(path);
      for (final (tab, page) in [
        (LunaHomePage.tabLunaKey, LunaChatListScreen.screenKey),
        (LunaHomePage.tabMomentsKey, MomentsScreen.screenKey),
        (LunaHomePage.tabMeKey, SettingsScreen.screenKey),
      ]) {
        await tester.tap(find.byKey(tab));
        await tester.pumpAndSettle();
        await pumpUntilIo(
          tester,
          () => wallpaperOn(page).evaluate().isNotEmpty && dockColor() == null,
        );
      }

      await tester.tap(find.byKey(SettingsScreen.appearanceEntryKey));
      await tester.pumpAndSettle();
      await pumpUntilIo(
        tester,
        () => wallpaperOn(AppearanceScreen.screenKey).evaluate().isNotEmpty,
      );
      await tester.scrollUntilVisible(
        find.text('主页背景'),
        240,
        scrollable: find.byType(Scrollable).first,
      );
      await tester.pumpAndSettle();
      expect(find.text('主页背景'), findsOneWidget);

      await tester.tap(find.byKey(AppearanceScreen.backButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(LunaHomePage.tabLunaKey));
      await tester.pumpAndSettle();
      await _openRoleChat(tester);

      expect(wallpaperOn(LunaChatScreen.screenKey), findsNothing);
      expect(
        LunaBackdropStyle.solidColorOf(
          tester.element(find.byKey(LunaChatScreen.topCenterCapsuleKey)),
        ),
        const Color(chatColor),
      );
    },
  );

  testWidgets('Home plus glass stays centered during tab return', (
    tester,
  ) async {
    final appearance = LunaRustBridge.appearanceConfig;
    final previous = appearance.value;
    addTearDown(() => appearance.value = previous);
    appearance.value = previous.copyWith(surfaceStyle: 'liquid_glass');
    await tester.pumpWidget(const LunaApp());
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(LunaHomePage.tabMeKey));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(LunaHomePage.tabLunaKey));
    await tester.pump();

    final button = find.byKey(LunaChatListScreen.plusButtonKey);
    final plus = find.descendant(
      of: button,
      matching: _glyph(const LunaGlyph.plus()),
    );
    final glass = find.ancestor(
      of: button,
      matching: find.byType(LiquidGlassBackdrop),
    );
    final render = tester.renderObject<RenderLiquidGlassBackdrop>(glass);
    final geometry = tester.widget<LiquidGlassBackdrop>(glass).geometryBuilder;
    // The shader uses screen coordinates at paint time, not current layout bounds.
    Offset? paintedCenter;
    render.geometryBuilder = (size) {
      final shape = geometry(size);
      if (render.debugDoingThisPaint) {
        paintedCenter = render.localToGlobal(shape.barRect.center);
      }
      return shape;
    };
    await tester.pump(const Duration(milliseconds: 16));
    final movingCenter = tester.getCenter(plus);
    expect(paintedCenter, offsetMoreOrLessEquals(movingCenter));
    await tester.pumpAndSettle();
    expect(tester.getCenter(plus), isNot(movingCenter));
    expect(paintedCenter, offsetMoreOrLessEquals(tester.getCenter(plus)));
  });

  testWidgets(
    'LunaApp renders 3-tab home with floating Liquid Glass dock and enters single-role chat page cleanly',
    (WidgetTester tester) async {
      await tester.pumpWidget(const LunaApp());
      // Verifies zero unbounded repeating tickers at rest (0% idle GPU/CPU).
      await tester.pumpAndSettle();

      // Home tab 1: WeChat-style Luna message list + floating 3-tab dock, NO settings button on home tab.
      expect(find.byKey(LunaChatListScreen.screenKey), findsOneWidget);
      expect(find.byKey(LunaChatListScreen.plusButtonKey), findsOneWidget);
      expect(find.byKey(LunaFloatingNavigationDock.dockKey), findsOneWidget);
      expect(find.bySemanticsLabel('设置'), findsNothing);
      expect(find.byIcon(Icons.search), findsNothing);
      expect(find.byIcon(Icons.mic), findsNothing);

      // Switch to Tab 2「朋友圈」
      await tester.tap(find.byKey(LunaHomePage.tabMomentsKey));
      await tester.pumpAndSettle();
      expect(find.byKey(MomentsScreen.screenKey), findsOneWidget);
      expect(find.text('朋友圈'), findsWidgets);

      // Switch to Tab 3「我」 (embedded SettingsScreen without back button)
      await tester.tap(find.byKey(LunaHomePage.tabMeKey));
      await tester.pumpAndSettle();
      expect(find.byKey(SettingsScreen.screenKey), findsOneWidget);
      expect(find.byKey(SettingsScreen.backButtonKey), findsNothing);
      expect(find.text('我的角色'), findsOneWidget);
      expect(find.text('记忆集'), findsOneWidget);

      // Switch back to Tab 1「消息」 and tap the default character row.
      await tester.tap(find.byKey(LunaHomePage.tabLunaKey));
      await tester.pumpAndSettle();
      await _openRoleChat(tester);

      // Top-left back button, top-center status capsule, & top-right role settings button exist.
      expect(find.byKey(LunaChatScreen.backButtonKey), findsOneWidget);
      expect(find.byKey(LunaChatScreen.topCenterCapsuleKey), findsOneWidget);
      expect(find.byKey(LunaChatScreen.settingsButtonKey), findsOneWidget);

      final LunaTopStatusLiquidPill topPill = tester
          .widget<LunaTopStatusLiquidPill>(
            find.byKey(LunaChatScreen.topCenterCapsuleKey),
          );
      expect(topPill.displayName, 'Luna');
      expect(topPill.isTyping, isFalse);
      expect(topPill.height, 46.0);
      expect(
        find.descendant(
          of: find.byKey(LunaChatScreen.topCenterCapsuleKey),
          matching: find.text('Luna'),
        ),
        findsOneWidget,
      );
      final Rect leftBtnRect = tester.getRect(
        find.byKey(LunaChatScreen.backButtonKey),
      );
      final Rect centerCapsuleRect = tester.getRect(
        find.byKey(LunaChatScreen.topCenterCapsuleKey),
      );
      expect(centerCapsuleRect.top, leftBtnRect.top);
      expect(centerCapsuleRect.bottom, leftBtnRect.bottom);
      final Rect rightBtnRect = tester.getRect(
        find.byKey(LunaChatScreen.settingsButtonKey),
      );
      final Size homeScreenSize =
          tester.view.physicalSize / tester.view.devicePixelRatio;
      expect(
        centerCapsuleRect.center.dx,
        closeTo(homeScreenSize.width * 0.5, 1.0),
      );
      expect(centerCapsuleRect.center.dy, closeTo(leftBtnRect.center.dy, 1.0));
      expect(centerCapsuleRect.center.dy, closeTo(rightBtnRect.center.dy, 1.0));

      // The empty composer exposes the four slots and reserves send for a draft.
      expect(find.byType(LiquidGlassInputBar), findsOneWidget);
      expect(find.byType(AnimatedSize), findsOneWidget);
      expect(find.byType(TextField), findsOneWidget);
      expect(find.byKey(LiquidGlassInputBar.plusButtonKey), findsOneWidget);
      expect(find.byKey(LiquidGlassInputBar.sendButtonKey), findsNothing);
      final stickerButton = find.byKey(LiquidGlassInputBar.stickerButtonKey);
      expect(stickerButton, findsOneWidget);
      expect(find.byIcon(Icons.mic), findsNothing);
      expect(find.byIcon(Icons.mic_none), findsNothing);
      expect(find.byIcon(Icons.search), findsNothing);

      // The drawer replaces an open keyboard at its measured height.
      final composer = find.byType(LiquidGlassInputBar);
      await tester.tap(find.byType(TextField));
      tester.view.viewInsets = FakeViewPadding(
        bottom: 240 * tester.view.devicePixelRatio,
      );
      addTearDown(tester.view.resetViewInsets);
      await tester.pumpAndSettle();
      final keyboardBar = tester.getBottomLeft(composer).dy;
      await tester.tap(find.byKey(LiquidGlassInputBar.plusButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(LiquidGlassInputBar.photoActionKey), findsOneWidget);
      tester.view.resetViewInsets();
      await tester.pumpAndSettle();
      expect(find.text('相册'), findsOneWidget);
      final panel = find.byKey(LunaComposerPanel.panelKey);
      expect(tester.getSize(panel).width, homeScreenSize.width);
      final panelRect = tester.getRect(panel);
      final slotWidth = (panelRect.width - 32) / 4;
      for (final (index, label) in ['相册', '拍照', '语音通话'].indexed) {
        expect(
          tester.getCenter(find.text(label)).dx,
          closeTo(panelRect.left + 16 + slotWidth * (index + .5), .1),
        );
      }
      expect(
        tester.getBottomLeft(panel).dy,
        closeTo(homeScreenSize.height, .1),
      );
      expect(tester.getBottomLeft(composer).dy, closeTo(keyboardBar, 1));

      await tester.tap(stickerButton);
      await tester.pumpAndSettle();
      expect(find.bySemanticsLabel('添加表情包'), findsOneWidget);
      final keyboardGlyph = tester.widget<LunaGlyph>(
        find.descendant(
          of: stickerButton,
          matching: find.byKey(const ValueKey('keyboard')),
        ),
      );
      expect(
        keyboardGlyph.color,
        LunaBackdropStyle.glassForegroundOf(tester.element(composer)),
      );
      expect(
        find.descendant(of: stickerButton, matching: find.byType(DecoratedBox)),
        findsNothing,
      );
      expect(tester.getBottomLeft(composer).dy, closeTo(keyboardBar, 1));
      await tester.tap(find.byType(TextField));
      tester.view.viewInsets = FakeViewPadding(
        bottom: 240 * tester.view.devicePixelRatio,
      );
      await tester.pumpAndSettle();
      expect(panel, findsNothing);
      expect(tester.getBottomLeft(composer).dy, closeTo(keyboardBar, 1));
      tester.view.resetViewInsets();
      await tester.pumpAndSettle();

      // Multiline typing expands smoothly inside the capsule and survives returning to list.
      await tester.enterText(find.byType(TextField), 'Line 1\nLine 2');
      await tester.pumpAndSettle();
      expect(find.text('Line 1\nLine 2'), findsOneWidget);

      await tester.tap(find.byKey(LunaChatScreen.backButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(LunaChatListScreen.screenKey), findsOneWidget);
      await _openRoleChat(tester);
      expect(find.text('Line 1\nLine 2'), findsOneWidget);
    },
  );

  testWidgets(
    'Chat list preview updates, long-press fluid menu pins role, and chat top-right opens role settings',
    (WidgetTester tester) async {
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();

      final defaultId = LunaRustBridge.defaultCharacterCardId;
      await _openRoleChat(tester, defaultId);

      // Send a message so preview populates on the message list.
      await tester.enterText(find.byType(TextField), '今天天气真好');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 120));

      // Return to message list before demo reply arrives and confirm user preview text is shown.
      await tester.tap(find.byKey(LunaChatScreen.backButtonKey));
      await tester.pumpAndSettle();
      expect(find.text('今天天气真好'), findsOneWidget);

      // Re-enter chat and open RoleSettingsScreen from top-right gear.
      await _openRoleChat(tester, defaultId);
      await tester.tap(find.byKey(LunaChatScreen.settingsButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(RoleSettingsScreen.screenKey), findsOneWidget);
      expect(
        tester
            .widget<RoleSettingsScreen>(find.byType(RoleSettingsScreen))
            .cardId,
        defaultId,
      );
      expect(find.byKey(RoleSettingsScreen.clearChatButtonKey), findsOneWidget);
      await tester.tap(find.bySemanticsLabel('返回'));
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(LunaChatScreen.backButtonKey));
      await tester.pumpAndSettle();

      // Long-pressing the character row opens the fluid context menu.
      await tester.longPress(
        find.byKey(LunaChatListScreen.roleTileKey(defaultId)),
      );
      await tester.pumpAndSettle();
      expect(find.text('置顶聊天'), findsOneWidget);
      expect(find.text('清空聊天记录'), findsOneWidget);
      await tester.tap(find.text('置顶聊天'));
      await tester.pumpAndSettle();
      expect(find.text('已置顶对话'), findsNothing);
    },
  );

  testWidgets(
    'Chat screen PopScope closes the drawer first and then pops to the list',
    (WidgetTester tester) async {
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();
      await _openRoleChat(tester);

      // Back closes the sheet while preserving the current chat route.
      await tester.tap(find.byKey(LiquidGlassInputBar.plusButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(LiquidGlassInputBar.photoActionKey), findsOneWidget);

      final NavigatorState nav = tester.state<NavigatorState>(
        find.byType(Navigator),
      );
      final bool handledMenuBack = await nav.maybePop();
      expect(handledMenuBack, isTrue);
      await tester.pumpAndSettle();

      expect(find.byKey(LiquidGlassInputBar.photoActionKey), findsNothing);
      expect(find.byType(LunaChatScreen), findsOneWidget);

      // Second back pops LunaChatScreen back to the Luna message list.
      await nav.maybePop();
      await tester.pumpAndSettle();
      expect(find.byType(LunaChatScreen), findsNothing);
      expect(find.byKey(LunaChatListScreen.screenKey), findsOneWidget);
    },
  );

  testWidgets('Chat drawer ignores a navigation-only keyboard inset', (
    WidgetTester tester,
  ) async {
    await tester.pumpWidget(const LunaApp());
    await tester.pumpAndSettle();
    await _openRoleChat(tester);

    final navigationBar = FakeViewPadding(
      bottom: 48 * tester.view.devicePixelRatio,
    );
    tester.view.viewPadding = navigationBar;
    addTearDown(tester.view.resetViewPadding);
    addTearDown(tester.view.resetViewInsets);
    await tester.tap(find.byType(TextField));
    tester.view.viewInsets = navigationBar;
    await tester.pumpAndSettle();
    tester.view.resetViewInsets();
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(LiquidGlassInputBar.stickerButtonKey));
    await tester.pumpAndSettle();
    expect(find.bySemanticsLabel('添加表情包').hitTestable(), findsOneWidget);
  });

  testWidgets(
    'Photo strip removes individual attachments and submits the remaining draft',
    (WidgetTester tester) async {
      LunaOutgoingMessage? sent;
      final photos = [
        const LunaPickedPhoto(path: '/tmp/sample_1.jpg', name: 'sample_1.jpg'),
        const LunaPickedPhoto(path: '/tmp/sample_2.jpg', name: 'sample_2.jpg'),
      ];

      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: Scaffold(
            backgroundColor: LunaColors.pureBlack,
            body: Align(
              alignment: Alignment.bottomCenter,
              child: StatefulBuilder(
                builder: (_, update) => LiquidGlassInputBar(
                  photos: photos,
                  onRemovePhoto: (photo) => update(() => photos.remove(photo)),
                  onSend: (message) => update(() {
                    sent = message;
                    photos.clear();
                  }),
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byKey(LiquidGlassInputBar.photoStripKey), findsOneWidget);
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
    'Legacy multi-conversation history merges chronologically per role without losing messages and preserves pins',
    (tester) async {
      final original = LunaRustBridge.personaLibrary.value;
      final defaultCard = original.cards.firstWhere((card) => card.isDefault);
      const other = CharacterCardDto(
        id: 'other_role',
        name: '另一角色',
        remarkName: '',
        description: '',
        characterSetting: '',
        relationshipBaseline: '',
        openingStatement: '',
        chatStyle: '',
        advancedPrompt: '',
        marks: '',
        avatarPath: '',
        isDefault: false,
        scene: '',
      );
      LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
        activeCardId: defaultCard.id,
        cards: [defaultCard, other],
      );
      addTearDown(() => LunaRustBridge.personaLibrary.value = original);

      final root = Directory.systemTemp.createTempSync('luna_role_merge_');
      LunaChatStorage.storageDirOverride = root.path;
      addTearDown(() {
        LunaChatStorage.resetForTest();
        root.deleteSync(recursive: true);
      });
      await tester.runAsync(
        () => seedPrivateHistory(
          const LunaChatHistorySnapshot(
            conversations: [
              LunaConversationSummary(id: "chat_1", title: "旧版默认会话"),
              LunaConversationSummary(
                id: "chat_2",
                title: "旧置顶会话",
                characterCardId: "other_role",
                isPinned: true,
              ),
              LunaConversationSummary(
                id: "chat_3",
                title: "最近会话",
                characterCardId: "other_role",
              ),
            ],
            messagesByConversation: {
              "chat_1": [
                LunaChatMessage(
                  id: "msg_1",
                  sender: LunaMessageSender.user,
                  text: "默认对话内容",
                  sentAtMs: 100,
                ),
              ],
              "chat_2": [
                LunaChatMessage(
                  id: "msg_2",
                  sender: LunaMessageSender.user,
                  text: "置顶旧内容",
                  sentAtMs: 200,
                ),
              ],
              "chat_3": [
                LunaChatMessage(
                  id: "msg_3",
                  sender: LunaMessageSender.user,
                  text: "对方最新内容",
                  sentAtMs: 300,
                ),
              ],
            },
            activeConversationId: "chat_1",
            conversationSeq: 3,
            messageSeq: 3,
          ),
        ),
      );
      await tester.runAsync(() async {
        final loading = readPrivateHistory();
        await tester.pumpWidget(LunaApp(key: UniqueKey()));
        await loading;
      });
      await pumpUntilIo(
        tester,
        () => find.text('对方最新内容').evaluate().isNotEmpty,
      );
      await tester.pumpAndSettle();

      // Pinned merged role sorts above the unpinned default role on Tab 1.
      final otherRowY = tester
          .getTopLeft(find.byKey(LunaChatListScreen.roleTileKey(other.id)))
          .dy;
      final defaultRowY = tester
          .getTopLeft(
            find.byKey(LunaChatListScreen.roleTileKey(defaultCard.id)),
          )
          .dy;
      expect(otherRowY, lessThan(defaultRowY));

      // Opening `other_role` reveals BOTH merged messages chronologically!
      await _openRoleChat(tester, other.id);
      expect(LunaRustBridge.activeCharacterCard.id, other.id);
      expect(find.text('置顶旧内容'), findsOneWidget);
      expect(find.text('对方最新内容'), findsOneWidget);
      expect(
        tester.getTopLeft(find.text('置顶旧内容')).dy,
        lessThan(tester.getTopLeft(find.text('对方最新内容')).dy),
      );
    },
  );

  testWidgets('DM launches only the new send after a greeting and re-entry', (
    tester,
  ) async {
    final library = LunaRustBridge.personaLibrary;
    final original = library.value;
    addTearDown(() => library.value = original);
    const card = CharacterCardDto(
      id: 'greeting_role',
      name: '小汐',
      remarkName: '',
      description: '',
      characterSetting: '',
      relationshipBaseline: '',
      openingStatement: '刚下班',
      chatStyle: '',
      advancedPrompt: '',
      marks: '',
      avatarPath: '',
      isDefault: false,
      scene: '',
    );
    library.value = PersonaLibraryDto(
      activeCardId: card.id,
      cards: [...original.cards, card],
    );
    await tester.pumpWidget(const LunaApp());
    await tester.pumpAndSettle();
    for (final text in ['到家了没', '我也到了']) {
      await _openRoleChat(tester, card.id);
      final greeting = find.text('刚下班');
      await tester.enterText(find.byType(TextField), text);
      await tester.pumpAndSettle();
      final before = tester.getTopLeft(greeting);
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pump();
      final sent = _findUserBubbles().last;
      final start = tester.getBottomRight(sent);
      expect(tester.getTopLeft(greeting), before);
      var previous = start;
      for (var frame = 0; frame < 15; frame++) {
        await tester.pump(const Duration(milliseconds: 16));
        final point = tester.getBottomRight(sent);
        expect(point.dx, closeTo(start.dx, .5));
        expect(previous.dy - point.dy, inInclusiveRange(0, 10));
        previous = point;
      }
      expect(start.dy - previous.dy, inInclusiveRange(30, 80));
      await _finishDemoReply(tester);
      await tester.tap(find.byKey(LunaChatScreen.backButtonKey));
      await tester.pumpAndSettle();
    }
  });

  testWidgets(
    'Chat feed renders the default purple user and dark gray AI capsules',
    (WidgetTester tester) async {
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();
      await _openRoleChat(tester);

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

      final LunaResolvedTheme chatTheme = LunaThemeScope.of(
        tester.element(_findUserBubbles()),
      );
      final Container userContainer = tester.widget<Container>(
        _findUserBubbles(),
      );
      final BoxDecoration userDecoration =
          userContainer.decoration! as BoxDecoration;
      expect(userDecoration.color, chatTheme.userBubbleColor);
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
      expect(userText.style?.color, chatTheme.userBubbleForeground);

      // The user bubble is immediate while the merge window is open.
      await tester.pump(const Duration(milliseconds: 250));
      expect(_findAiBubbles(), findsNothing);

      // The AI bubble arrives after the merge window and typing.
      await _finishDemoReply(tester);

      expect(_findUserBubbles(), findsOneWidget);
      expect(_findAiBubbles(), findsOneWidget);

      final Container aiContainer = tester.widget<Container>(_findAiBubbles());
      final BoxDecoration aiDecoration =
          aiContainer.decoration! as BoxDecoration;
      expect(aiDecoration.color, chatTheme.aiBubbleColor);
      expect(aiDecoration.boxShadow, isNull);
      expect(aiDecoration.borderRadius, BorderRadius.circular(22.0));
      expect(aiDecoration.border, isNull);

      final Align aiAlign = tester.widget<Align>(
        find.ancestor(of: _findAiBubbles(), matching: find.byType(Align)).first,
      );
      expect(aiAlign.alignment, Alignment.centerLeft);

      final Text aiText = tester.widget<Text>(
        find.descendant(of: _findAiBubbles(), matching: find.byType(Text)),
      );
      expect(aiText.data, '在的呀，今天想聊点什么？');
      expect(aiText.style?.color, chatTheme.aiBubbleForeground);
      expect(aiText.textWidthBasis, TextWidthBasis.longestLine);
    },
  );

  testWidgets(
    'Switching characters keeps pending AI replies with their owners',
    (WidgetTester tester) async {
      final original = LunaRustBridge.personaLibrary.value;
      final defaultCard = original.cards.firstWhere((card) => card.isDefault);
      const other = CharacterCardDto(
        id: 'other_timer_role',
        name: '小汐',
        remarkName: '',
        description: '',
        characterSetting: '',
        relationshipBaseline: '',
        openingStatement: '',
        chatStyle: '',
        advancedPrompt: '',
        marks: '',
        avatarPath: '',
        isDefault: false,
        scene: '',
      );
      LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
        activeCardId: defaultCard.id,
        cards: [defaultCard, other],
      );
      addTearDown(() => LunaRustBridge.personaLibrary.value = original);

      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();
      await _openRoleChat(tester, defaultCard.id);

      // Send message then switch to another character before the merge window closes.
      await tester.enterText(find.byType(TextField), '等待回复的消息');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 200));
      expect(_findUserBubbles(), findsOneWidget);
      expect(_findAiBubbles(), findsNothing);

      await tester.tap(find.byKey(LunaChatScreen.backButtonKey));
      await tester.pumpAndSettle();
      await _openRoleChat(tester, other.id);
      await tester.pump(const Duration(milliseconds: 700));
      await tester.pumpAndSettle();

      // The new role's chat stays empty while the original role replies.
      expect(_findUserBubbles(), findsNothing);
      expect(_findAiBubbles(), findsNothing);

      // The original role completes its reply on its own schedule.
      await tester.tap(find.byKey(LunaChatScreen.backButtonKey));
      await tester.pumpAndSettle();
      await _openRoleChat(tester, defaultCard.id);
      await tester.pump(const Duration(seconds: 8));
      await tester.pumpAndSettle();
      expect(_findUserBubbles(), findsOneWidget);
      expect(_findAiBubbles(), findsOneWidget);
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
    await tester.pumpAndSettle();
    await _openRoleChat(tester);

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
    await _finishDemoReply(tester);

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
    await _finishDemoReply(tester);

    expect(_findUserBubbles(), findsNWidgets(2));
    expect(_findAiBubbles(), findsNWidgets(2));
    expect(
      find.descendant(
        of: _findAiBubbles(),
        matching: find.text('收到这张照片啦，画面很有质感，想让我帮你看看什么？'),
      ),
      findsOneWidget,
    );
    await waitForFileImages(tester);
    await tester.pumpWidget(const SizedBox.shrink());
    await readDurableDrafts(tester);
  });

  testWidgets('The list previews a long chat before paging it on first open', (
    tester,
  ) async {
    final root = Directory.systemTemp.createTempSync('luna_chat_entry_');
    LunaChatStorage.storageDirOverride = root.path;
    addTearDown(() {
      LunaChatStorage.resetForTest();
      root.deleteSync(recursive: true);
    });
    const chatId = 'chat_1';
    final messages = [
      for (var i = 0; i < 540; i++)
        LunaChatMessage(
          id: 'msg_${i + 1}',
          sender: i.isEven ? LunaMessageSender.user : LunaMessageSender.ai,
          text: List.filled(i < 60 ? 1 : i % 8 + 2, '历史消息 $i').join('\n'),
        ),
      const LunaChatMessage(
        id: 'msg_541',
        sender: LunaMessageSender.ai,
        text: '最新一条消息',
      ),
    ];
    final saved = await tester.runAsync(
      () => seedPrivateHistory(
        LunaChatHistorySnapshot(
          conversations: const [
            LunaConversationSummary(
              id: chatId,
              title: '会话入口测试',
              characterCardId: 'luna_default',
            ),
          ],
          messagesByConversation: {chatId: messages},
          activeConversationId: null,
          conversationSeq: 1,
          messageSeq: messages.length,
        ),
      ),
    );
    expect(saved, isTrue);
    final db = privateChatFixture(root.path);
    final openHistory = Completer<void>();
    db.beforePage = (_) => openHistory.future;
    await tester.pumpWidget(const LunaApp());
    await pumpUntilIo(tester, () => find.text('最新一条消息').evaluate().isNotEmpty);
    await tester.pumpAndSettle();
    expect(db.pageReads, isEmpty);
    await tester.tap(
      find.byKey(LunaChatListScreen.roleTileKey('luna_default')),
    );
    await tester.pumpAndSettle();
    await pumpUntilIo(
      tester,
      () =>
          db.pageReads.isNotEmpty &&
          find.byType(LiquidGlassInputBar).evaluate().isNotEmpty,
    );
    expect(db.pageReads, [chatId]);
    final composer = tester.widget<LiquidGlassInputBar>(
      find.byType(LiquidGlassInputBar),
    );
    expect(composer.onSubmit, isNull);
    openHistory.complete();
    await waitForComposer(tester);
    await tester.pumpAndSettle();
    expect(db.pageReads, [chatId]);
    final latest = find.byKey(LunaChatFeed.aiBubbleKey('msg_541'));
    expect(latest.hitTestable(), findsOneWidget);
    expect(find.text('历史消息 0'), findsNothing);

    final feed = find.byKey(LunaChatFeed.feedListKey);
    await tester.drag(feed, const Offset(0, 520));
    await tester.pumpAndSettle();
    expect(latest.hitTestable(), findsNothing);
    final scroll = tester
        .state<ScrollableState>(
          find.descendant(of: feed, matching: find.byType(Scrollable)).first,
        )
        .position;
    final initialMin = scroll.minScrollExtent;
    scroll.jumpTo(initialMin + 100);
    await pumpUntilIo(tester, () => scroll.minScrollExtent < initialMin);
    await tester.pumpAndSettle();
    expect(db.pageReads, [chatId, chatId]);
    await tester.tap(find.byKey(LunaChatScreen.backButtonKey));
    await tester.pumpAndSettle();

    await _openRoleChat(tester, 'luna_default');
    expect(latest.hitTestable(), findsOneWidget);
    expect(db.pageReads, [chatId, chatId]);
  });

  testWidgets(
    'Chat feed orders messages top-down starting below top header and supports scrolling on long chats',
    (WidgetTester tester) async {
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();
      await _openRoleChat(tester);

      final Size screenSize =
          tester.view.physicalSize / tester.view.devicePixelRatio;
      final Rect headerCapsuleRect = tester.getRect(
        find.byKey(LunaChatScreen.topCenterCapsuleKey),
      );

      // 1. Send first message and wait for AI reply.
      await tester.enterText(find.byType(TextField), 'First message at top');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await _finishDemoReply(tester);

      // 2. Send second message and wait for AI reply.
      await tester.enterText(find.byType(TextField), 'Second message below');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await _finishDemoReply(tester);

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
        await _finishDemoReply(tester);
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
      await _finishDemoReply(tester);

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
    'Customize fullscreen screen renders pure-black Liquid Glass IA with varied rim angles, LAN endpoint validation, vault save, and manual model catalog',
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
      expect(hubScaffold.backgroundColor, Colors.transparent);
      expect(find.text('模型'), findsOneWidget);
      expect(find.text('文本模型'), findsOneWidget);
      expect(find.text('生图模型'), findsOneWidget);

      // Enter text model settings and check the shared model picker.
      await tester.tap(find.byKey(CustomizeScreen.textModelEntryKey));
      await tester.pumpAndSettle();

      final Scaffold scaffold = tester.widget<Scaffold>(
        find.byKey(CustomizeScreen.textScreenKey),
      );
      expect(scaffold.backgroundColor, Colors.transparent);
      expect(find.text('文本模型'), findsOneWidget);
      expect(find.text('API 协议'), findsOneWidget);
      expect(find.text('API 地址'), findsOneWidget);
      expect(find.text('API 密钥'), findsOneWidget);
      expect(find.text('选择模型'), findsOneWidget);
      expect(find.text('模型目录'), findsNothing);

      // Switching protocol updates default base URL automatically.
      await tester.tap(find.text('Anthropic'));
      await tester.pumpAndSettle();
      final TextField baseUrlField = tester.widget<TextField>(
        find.byKey(CustomizeScreen.baseUrlFieldKey),
      );
      expect(baseUrlField.controller?.text, 'https://api.anthropic.com/v1');

      // A user-configured LAN endpoint can be saved before a key is added.
      await tester.enterText(
        find.byKey(CustomizeScreen.baseUrlFieldKey),
        'http://192.168.1.114:3425/v1',
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(CustomizeScreen.saveButtonKey));
      await tester.pumpAndSettle();
      final lan = LunaRustBridge.textModelFor(
        LunaRustBridge.activeCharacterCard.id,
      ).value;
      expect(lan.baseUrl, 'http://192.168.1.114:3425/v1');
      expect(lan.hasApiKey, isFalse);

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

      final firstPool = jsonDecode(storedKeySet!) as Map<String, dynamic>;
      expect(firstPool['keys'], ['sk-ant-api03-testkey9988']);
      expect(firstPool['ids'], hasLength(1));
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
      expect(
        LunaRustBridge.modelKeySelection(
          LunaModelKeyScope.text,
          LunaRustBridge.activeCharacterCard.id,
        )!.activeIndex,
        0,
      );
      expect(LunaRustBridge.providerConfig.value.primaryModel, isEmpty);
      expect(
        LunaRustBridge.providerConfig.value.baseUrl,
        'https://api.anthropic.com/v1',
      );

      _expectWhiteSparkle(tester, CustomizeScreen.primaryModelRowKey);
      final modelRow = find.byKey(CustomizeScreen.primaryModelRowKey);
      final motion = tester
          .widget<LunaModelPicker>(find.byType(LunaModelPicker))
          .motion;
      await tester.tap(modelRow);
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 80));
      final opening = motion.value;
      expect(opening, inExclusiveRange(0, 1));
      await tester.tap(modelRow);
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 110));
      expect(motion.value, lessThan(opening));
      await tester.pumpAndSettle();
      expect(find.byKey(LunaModelPicker.panelKey), findsNothing);
      await tester.tap(modelRow);
      await tester.pumpAndSettle();
      expect(find.byKey(LunaModelPicker.fetchKey), findsOneWidget);
      await tester.tap(find.byKey(CustomizeScreen.textBackButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(LunaModelPicker.panelKey), findsNothing);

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
          .widgetList<LunaSurface>(find.byType(LunaSurface))
          .map((LunaSurface c) => c.rimAngleRad)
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

  testWidgets(
    'Root page keeps its state while a glass route opens and closes',
    (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          home: LunaRootRouteParallaxHost(
            child: Scaffold(
              body: Builder(
                builder: (context) => Column(
                  children: [
                    const TextField(),
                    TextButton(
                      onPressed: () => Navigator.of(context).push<void>(
                        LunaGlassPageRoute<void>(
                          builder: (_) => const Scaffold(body: Text('Detail')),
                        ),
                      ),
                      child: const Text('Open'),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
      await tester.enterText(find.byType(TextField), 'Retained draft');
      await tester.tap(find.text('Open'));
      await tester.pumpAndSettle();
      expect(find.text('Detail'), findsOneWidget);
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(find.text('Retained draft'), findsOneWidget);
    },
  );

  testWidgets(
    'compact model summaries and options show distinct model suffixes',
    (tester) async {
      tester.view.physicalSize = const Size(320, 800);
      tester.view.devicePixelRatio = 1;
      tester.platformDispatcher.textScaleFactorTestValue = 1.3;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
      final provider = LunaRustBridge.providerConfig;
      final previous = provider.value;
      addTearDown(() => provider.value = previous);
      const id = 'shared-model-family-2026-chat';
      await LunaRustBridge.saveCustomizeConfig(
        cardId: LunaRustBridge.activeCharacterCard.id,
        protocol: ApiProtocol.openAiCompatible,
        baseUrl: 'https://api.example.com/v1',
        primaryModel: id,
        models: const [
          ModelCatalogEntry(
            id: id,
            displayName: id,
            ownedBy: '',
            isManual: true,
          ),
        ],
      );
      await tester.pumpWidget(
        MaterialApp(theme: buildLunaTheme(), home: const CustomizeScreen()),
      );
      await tester.pumpAndSettle();
      void expectVisible(int count) {
        final labels = find.text(id);
        expect(labels, findsNWidgets(count));
        for (final label in tester.renderObjectList<RenderParagraph>(labels)) {
          expect(label.didExceedMaxLines, isFalse);
        }
      }

      expectVisible(1);
      await tester.tap(find.byKey(CustomizeScreen.textModelEntryKey));
      await tester.pumpAndSettle();
      expectVisible(1);
      await tester.tap(find.byKey(CustomizeScreen.primaryModelRowKey));
      await tester.pumpAndSettle();
      expectVisible(2);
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

    final panel = find.byKey(LunaModelPicker.panelKey);
    final badge = find.descendant(
      of: panel,
      matching: find.byWidgetPredicate(
        (widget) =>
            widget is DecoratedBox &&
            widget.decoration is BoxDecoration &&
            (widget.decoration as BoxDecoration).shape == BoxShape.circle,
      ),
    );
    BoxDecoration badgeDecoration() =>
        tester.widget<DecoratedBox>(badge).decoration as BoxDecoration;
    expect(
      badgeDecoration().color,
      LunaThemeScope.of(tester.element(panel)).accentColor,
    );

    LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
      accentColor: 0xFF071936,
      chatBgImagePath: '',
      settingsBgImagePath: '',
      customColorMask: LunaCustomColorBit.accent,
    );
    await tester.pump();

    expect(badgeDecoration().color, const Color(0xFF071936));
    final check = find.descendant(
      of: badge,
      matching: _glyph(const LunaGlyph.check()),
    );
    expect(tester.widget<LunaGlyph>(check).color, LunaColors.pureWhite);
    await tester.tap(find.bySemanticsLabel('移除 fixture-model'));
    await tester.pumpAndSettle();
    expect(find.byKey(LunaModelPicker.fetchKey), findsOneWidget);
    expect(find.text('fixture-model'), findsNothing);
  });

  testWidgets(
    'global settings opens the fixed role editor and preserves appearance and about',
    (WidgetTester tester) async {
      addTearDown(() {
        LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance;
      });

      await tester.runAsync(LunaRustBridge.ensureInitialized);
      final id = LunaRustBridge.activeCharacterCard.id;
      await tester.pumpWidget(
        MaterialApp(theme: buildLunaTheme(), home: const SettingsScreen()),
      );
      await tester.pumpAndSettle();

      final Scaffold scaffold = tester.widget<Scaffold>(
        find.byKey(SettingsScreen.screenKey),
      );
      expect(scaffold.backgroundColor, Colors.transparent);
      expect(find.text('设置'), findsOneWidget);
      expect(find.text('自定义'), findsNothing);
      expect(find.text('我的角色'), findsOneWidget);
      expect(find.text('记忆集'), findsOneWidget);
      expect(find.text('沉浸模式'), findsNothing);
      expect(find.text('当前人设'), findsNothing);
      expect(find.text('主题'), findsOneWidget);
      await tester.scrollUntilVisible(
        find.byKey(SettingsScreen.aboutRowKey),
        240,
        scrollable: find.byType(Scrollable).first,
      );
      await tester.pumpAndSettle();
      final transferCard = find.ancestor(
        of: find.byKey(SettingsScreen.aboutRowKey),
        matching: find.byType(LunaSurface),
      );
      final actions = find.descendant(
        of: transferCard,
        matching: find.byType(LunaSettingsRow),
      );
      expect(
        tester.widgetList<LunaSettingsRow>(actions).map((row) => row.title),
        ['备份与恢复', '检查更新', '全局日志', '关于 Luna'],
      );

      await tester.scrollUntilVisible(
        find.byKey(SettingsScreen.personaEntryKey),
        -240,
        scrollable: find.byType(Scrollable).first,
      );
      await tester.ensureVisible(find.byKey(SettingsScreen.personaEntryKey));
      await tester.drag(
        find.byType(Scrollable).first,
        const Offset(0, 180),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(SettingsScreen.personaEntryKey));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(ValueKey(id)));
      await tester.pumpAndSettle();
      expect(find.byKey(RoleSettingsScreen.screenKey), findsOneWidget);
      await tester.tap(find.text('人设'));
      await tester.pumpAndSettle();
      expect(find.byKey(PersonaScreen.screenKey), findsOneWidget);
      expect(find.text('当前人设'), findsNothing);
      await tester.enterText(find.byKey(PersonaScreen.nameFieldKey), '星野');
      await tester.tap(find.byKey(PersonaScreen.saveButtonKey));
      await tester.pumpAndSettle();
      expect(LunaRustBridge.characterCard(id)?.name, '星野');
      await tester.tap(find.byKey(PersonaScreen.backButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.text('模型'));
      await tester.pumpAndSettle();
      expect(find.byKey(CustomizeScreen.textModelEntryKey), findsOneWidget);
      expect(find.byKey(CustomizeScreen.imageModelEntryKey), findsOneWidget);
      await tester.tap(find.byKey(CustomizeScreen.backButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.bySemanticsLabel('返回'));
      await tester.pumpAndSettle();
      await tester.tap(find.bySemanticsLabel('返回'));
      await tester.pumpAndSettle();

      // Open Theme screen and change the independent accent.
      await tester.tap(find.byKey(SettingsScreen.appearanceEntryKey));
      await tester.pumpAndSettle();
      expect(find.byKey(AppearanceScreen.screenKey), findsOneWidget);
      expect(find.text('全局配色'), findsNothing);
      final appearanceScroll = find.byType(Scrollable).first;
      await tester.scrollUntilVisible(
        find.text('强调色'),
        240,
        scrollable: appearanceScroll,
      );
      await tester.pumpAndSettle();
      expect(find.text('强调色'), findsOneWidget);

      final accentChip = find.byKey(const ValueKey('accent_${0xFF5BB8FF}'));
      await tester.ensureVisible(accentChip);
      await tester.pumpAndSettle();
      await tester.tap(accentChip);
      await tester.pumpAndSettle();
      expect(LunaRustBridge.appearanceConfig.value.accentColor, 0xFF5BB8FF);

      await tester.scrollUntilVisible(
        find.text('主页背景'),
        240,
        scrollable: appearanceScroll,
      );
      await tester.pumpAndSettle();
      expect(find.text('聊天背景'), findsOneWidget);
      expect(find.text('主页背景'), findsOneWidget);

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

      await tester.pump(const Duration(seconds: 3));
      await tester.pumpAndSettle();
    },
  );

  testWidgets('memory collection counts and fixed role memory stay isolated', (
    WidgetTester tester,
  ) async {
    await LunaRustBridge.saveCharacterCardEntry(
      const CharacterCardDto(
        id: 'card_mem_a',
        name: '小星',
        remarkName: '',
        description: '温柔猫娘',
        characterSetting: '温柔粘人',
        relationshipBaseline: '',
        openingStatement: '',
        chatStyle: '',
        advancedPrompt: '',
        marks: '',
        avatarPath: '',
        isDefault: false,
        scene: '',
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
        relationshipBaseline: '',
        openingStatement: '',
        chatStyle: '',
        advancedPrompt: '',
        marks: '',
        avatarPath: '',
        isDefault: false,
        scene: '',
      ),
      setActive: true,
    );
    await LunaRustBridge.saveMemoryEntry(
      cardId: 'card_mem_b',
      content: '月圆之夜在竹林相见',
      importance: 5,
      pinned: false,
    );

    await tester.pumpWidget(const MaterialApp(home: MemoryCollectionScreen()));
    await tester.pumpAndSettle();
    expect(find.text('1 条'), findsNWidgets(2));
    await tester.tap(find.text('小星'));
    await tester.pumpAndSettle();
    expect(find.byKey(CharacterMemoryScreen.screenKey), findsOneWidget);
    expect(find.textContaining('樱花拿铁'), findsWidgets);
    expect(find.textContaining('月圆之夜'), findsNothing);
    expect(find.text('当前人设'), findsNothing);
    expect(LunaRustBridge.activeCharacterCard.id, 'card_mem_b');
  });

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
          relationshipBaseline: '',
          openingStatement: '',
          chatStyle: '',
          advancedPrompt: '',
          marks: '',
          avatarPath: '',
          isDefault: true,
          scene: '',
        ),
        setActive: true,
      );

      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();
      await _openRoleChat(tester, 'luna_default');

      // At rest, pill displays remarkName (`小月亮`).
      expect(
        find.descendant(
          of: find.byKey(LunaChatScreen.topCenterCapsuleKey),
          matching: find.text('小月亮'),
        ),
        findsOneWidget,
      );
      final double restingWidth = tester
          .getSize(find.byKey(LunaChatScreen.topCenterCapsuleKey))
          .width;

      // Send a message -> pill fluidly widens into `对方正在输入`.
      await tester.enterText(find.byType(TextField), '晚安呀');
      await tester.pump();
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pump(const Duration(milliseconds: 2200));
      final pill = find.byKey(LunaChatScreen.topCenterCapsuleKey);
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
          .getSize(find.byKey(LunaChatScreen.topCenterCapsuleKey))
          .width;
      expect(typingWidth, greaterThan(restingWidth + 30.0));

      // After AI reply settles, pill smoothly contracts back to `小月亮`.
      await tester.pump(const Duration(seconds: 6));
      await tester.pumpAndSettle();
      expect(
        find.descendant(
          of: find.byKey(LunaChatScreen.topCenterCapsuleKey),
          matching: find.text('小月亮'),
        ),
        findsOneWidget,
      );
      final double contractedWidth = tester
          .getSize(find.byKey(LunaChatScreen.topCenterCapsuleKey))
          .width;
      expect(contractedWidth, closeTo(restingWidth, 1.5));
    },
  );

  testWidgets(
    'Sub-page header title morphs in-place into Liquid Glass toast and PersonaScreen restores clean card structure with avatar',
    (WidgetTester tester) async {
      // 1. Sub-page in-place title morph on PersonaScreen save.
      await tester.pumpWidget(const MaterialApp(home: PersonaScreen()));
      await tester.pumpAndSettle();
      expect(find.text('人设'), findsOneWidget);
      expect(find.text('开场白'), findsNothing);
      expect(find.byKey(PersonaScreen.avatarPickKey), findsOneWidget);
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
      expect(find.text('选择模型'), findsOneWidget);
      expect(find.text('模型目录'), findsNothing);
      await tester.tap(find.byKey(ImageModelConfigScreen.saveButtonKey));
      await tester.pumpAndSettle();
      expect(find.text('请选择生图模型'), findsOneWidget);
      expect(find.text('已保存生图配置'), findsNothing);
      await tester.tap(find.byKey(LunaModelPicker.addKey));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byWidgetPredicate(
          (widget) =>
              widget is TextField && widget.decoration?.hintText == '模型 ID',
        ),
        'manual-image-fixture',
      );
      await tester.tap(find.text('添加'));
      await tester.pumpAndSettle();
      expect(find.bySemanticsLabel('移除 manual-image-fixture'), findsOneWidget);
      final selectedModel = find.descendant(
        of: find.byKey(LunaModelPicker.panelKey),
        matching: find.text('manual-image-fixture'),
      );
      await tester.tap(selectedModel);
      await tester.pumpAndSettle();
      expect(find.byKey(LunaModelPicker.panelKey), findsNothing);
      expect(find.text('manual-image-fixture'), findsOneWidget);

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

    await seedPrivateHistory(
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

    final LunaChatHistorySnapshot? loaded = await readPrivateHistory();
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
    await seedPrivateHistory(
      const LunaChatHistorySnapshot(
        conversations: <LunaConversationSummary>[],
        messagesByConversation: <String, List<LunaChatMessage>>{},
        activeConversationId: null,
        conversationSeq: 1,
        messageSeq: 2,
      ),
    );
    await LunaChatStorage.flushPending();
    final LunaChatHistorySnapshot? afterDelete = await readPrivateHistory();
    expect(afterDelete, isNotNull);
    expect(afterDelete!.conversations, isEmpty);
    expect(afterDelete.messagesByConversation, isEmpty);
  });

  testWidgets(
    'LunaApp hydrates persisted chat history on cold start and completely clears on confirmed role-settings clear',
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
      await tester.runAsync(
        () => seedPrivateHistory(
          const LunaChatHistorySnapshot(
            conversations: [
              LunaConversationSummary(
                id: "chat_1",
                title: "永久保存的回忆",
                isPinned: true,
                isArchived: false,
              ),
            ],
            messagesByConversation: {
              "chat_1": [
                LunaChatMessage(
                  id: "msg_1",
                  sender: LunaMessageSender.user,
                  text: "退出后台也不能丢哦",
                  reactionEmoji: "❤️",
                ),
                LunaChatMessage(
                  id: "msg_2",
                  sender: LunaMessageSender.ai,
                  text: "放心啦，我都好好收着呢。",
                ),
              ],
            },
            activeConversationId: "chat_1",
            conversationSeq: 1,
            messageSeq: 2,
          ),
        ),
      );

      // 1. Cold-boot LunaApp and confirm full restoration!
      await tester.runAsync(() async {
        final loading = readPrivateHistory();
        await tester.pumpWidget(LunaApp(key: UniqueKey()));
        await loading;
      });
      await pumpUntilIo(
        tester,
        () => find.text('放心啦，我都好好收着呢。').evaluate().isNotEmpty,
      );
      await tester.pumpAndSettle();
      expect(find.text('放心啦，我都好好收着呢。'), findsOneWidget);

      await _openRoleChat(tester, LunaRustBridge.defaultCharacterCardId);
      expect(find.text('退出后台也不能丢哦'), findsOneWidget);
      expect(find.text('放心啦，我都好好收着呢。'), findsOneWidget);
      expect(find.text('❤️'), findsOneWidget);

      // 2. Clear chat history from RoleSettingsScreen with double confirmation.
      await tester.tap(find.byKey(LunaChatScreen.settingsButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(RoleSettingsScreen.clearChatButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.text('清空'));
      await tester.pump();
      bool? flushed;
      unawaited(LunaChatStorage.flushPending().then((v) => flushed = v));
      await pumpUntilIo(tester, () => flushed != null);
      expect(flushed, isTrue);
      await tester.pump(const Duration(milliseconds: 2600));
      await tester.pumpAndSettle();

      await tester.tap(find.bySemanticsLabel('返回'));
      await tester.pumpAndSettle();
      expect(find.text('退出后台也不能丢哦'), findsNothing);
      final durable = (await readWidgetPrivateHistory(tester))!;
      expect(durable.conversations.single.title, isNot('永久保存的回忆'));
      expect(durable.messagesByConversation.values.single, isEmpty);
    },
  );
}
