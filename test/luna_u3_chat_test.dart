import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_action_capsule.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_composer_drawer.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_switch.dart';
import 'package:luna/widgets/luna_group_mention_picker.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_soft_scroll_edges.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_top_status_pill.dart';

void main() {
  tearDown(() {
    LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance;
  });

  testWidgets(
    'Chat wallpaper local Monet isolates chat seed from home and respects manual overrides',
    (WidgetTester tester) async {
      const int chatSeed = 0xFF2E7D32;
      const int systemSeed = 0xFF1565C0;
      const int customUserBubble = 0xFF793043;

      final config = lunaDefaultAppearance.copyWith(
        themeMode: 'light',
        monetEnabled: true,
        homeWallpaperSeed: 0,
        chatWallpaperSeed: chatSeed,
        userBubbleColor: customUserBubble,
        customColorMask: LunaCustomColorBit.userBubble,
      );

      // Home resolution must NOT leak chatWallpaperSeed when homeWallpaperSeed == 0.
      final homeTheme = LunaThemeResolver.resolve(
        config,
        platformBrightness: Brightness.light,
        systemAccent: const Color(systemSeed),
        preferChatWallpaper: false,
      );
      expect(homeTheme.seedColor, const Color(systemSeed));
      expect(homeTheme.monetSource, LunaMonetSource.system);

      // Chat resolution picks chatWallpaperSeed while preserving custom userBubble.
      final chatTheme = LunaThemeResolver.resolve(
        config,
        platformBrightness: Brightness.light,
        systemAccent: const Color(systemSeed),
        preferChatWallpaper: true,
      );
      expect(chatTheme.seedColor, const Color(chatSeed));
      expect(chatTheme.monetSource, LunaMonetSource.wallpaper);
      expect(chatTheme.userBubbleColor, const Color(customUserBubble));
      expect(chatTheme.isCustomUserBubble, isTrue);
      expect(chatTheme.isCustomAiBubble, isFalse);

      // Verify LunaPageBackdrop(isChat: true) establishes the local Monet scope
      // beneath a home-seeded LunaPrismHost.
      LunaRustBridge.appearanceConfig.value = config;
      LunaResolvedTheme? observedInChat;
      await tester.pumpWidget(
        MaterialApp(
          home: LunaPrismHost(
            resolved: homeTheme,
            child: Scaffold(
              body: LunaPageBackdrop(
                isChat: true,
                adaptiveGlass: true,
                child: Builder(
                  builder: (context) {
                    observedInChat = LunaThemeScope.of(context);
                    return const SizedBox.expand();
                  },
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(observedInChat, isNotNull);
      expect(observedInChat!.seedColor, const Color(chatSeed));
      expect(observedInChat!.userBubbleColor, const Color(customUserBubble));
      expect(observedInChat!.accentColor, isNot(homeTheme.accentColor));
    },
  );

  testWidgets(
    'Chat facade surfaces use zero LiquidGlassBackdrop shaders in standard mode and restore them in liquid_glass',
    (WidgetTester tester) async {
      final controller = TextEditingController(text: '晚风好温柔');
      addTearDown(controller.dispose);

      Widget buildChatSurfaceHarness() {
        final config = LunaRustBridge.appearanceConfig.value;
        final resolved = LunaThemeResolver.resolve(
          config,
          platformBrightness: Brightness.dark,
        );
        return MaterialApp(
          home: LunaPrismHost(
            resolved: resolved,
            child: Scaffold(
              body: LunaPageBackdrop(
                isChat: true,
                adaptiveGlass: true,
                child: Stack(
                  children: [
                    Positioned.fill(
                      child: LunaChatFeed(
                        conversationId: 'u3_conv',
                        messages: const [
                          LunaChatMessage(
                            id: 'u1',
                            sender: LunaMessageSender.user,
                            text: '今天天气好好',
                            reactionEmoji: '✨',
                          ),
                          LunaChatMessage(
                            id: 'a1',
                            sender: LunaMessageSender.ai,
                            text: '一起出去走走？',
                            replyToMessageId: 'u1',
                          ),
                        ],
                      ),
                    ),
                    const Positioned(
                      top: 12,
                      left: 16,
                      right: 16,
                      child: Center(
                        child: LunaTopStatusLiquidPill(
                          displayName: 'Luna',
                          isTyping: false,
                          accentColor: LunaColors.sakuraPink,
                        ),
                      ),
                    ),
                    Positioned(
                      left: 16,
                      right: 16,
                      bottom: 240,
                      child: LunaGroupMentionPicker(
                        members: const [
                          GroupMemberDto(
                            cardId: 'c1',
                            nickname: '阿泽',
                            roleSummary: '',
                            joinedAtMs: 0,
                          ),
                        ],
                        maxHeight: 160,
                        onPick: (_) {},
                        onHeightChanged: (_) {},
                      ),
                    ),
                    Positioned(
                      left: 16,
                      right: 16,
                      bottom: 160,
                      child: LiquidGlassInputBar(
                        controller: controller,
                        replySource: const LunaChatMessage(
                          id: 'u1',
                          sender: LunaMessageSender.user,
                          text: '今天天气好好',
                        ),
                        onCancelReply: () {},
                      ),
                    ),
                    Positioned(
                      left: 0,
                      right: 0,
                      bottom: 0,
                      height: 150,
                      child: LunaComposerPanel(
                        drawer: LunaComposerDrawer.more,
                        onAlbum: () {},
                        onCamera: () {},
                        onManageStickers: () {},
                        onSticker: (_) {},
                      ),
                    ),
                    LunaActionCapsule(
                      anchor: const Offset(200, 140),
                      actions: [(label: '复制', key: null, onTap: () {})],
                    ),
                  ],
                ),
              ),
            ),
          ),
        );
      }

      // Standard Material You mode: zero LiquidGlassBackdrop & zero LunaSoftEdgePass.
      LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
        surfaceStyle: 'standard',
        themeMode: 'dark',
        pureBlack: true,
      );
      await tester.pumpWidget(buildChatSurfaceHarness());
      await tester.pumpAndSettle();

      expect(find.byType(LiquidGlassBackdrop), findsNothing);
      expect(find.byType(LunaSoftEdgePass), findsNothing);
      expect(find.byKey(LunaGroupMentionPicker.panelKey), findsOneWidget);
      expect(find.byKey(LunaComposerPanel.panelKey), findsOneWidget);
      expect(find.byKey(LiquidGlassInputBar.replyPreviewKey), findsOneWidget);

      // Liquid Glass opt-in mode: restores refractive LiquidGlassBackdrop surfaces.
      LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
        surfaceStyle: 'liquid_glass',
        themeMode: 'dark',
      );
      await tester.pumpWidget(buildChatSurfaceHarness());
      await tester.pumpAndSettle();

      expect(find.byType(LiquidGlassBackdrop), findsAtLeastNWidgets(4));
    },
  );

  testWidgets(
    'Wallpapered soft scroll edges use zero ShaderMask and repaint cleanly on wallpaper/size change',
    (WidgetTester tester) async {
      final tempDir = Directory.systemTemp.createTempSync('luna_wp_edge_');
      addTearDown(() {
        PaintingBinding.instance.imageCache.clear();
        try {
          if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
        } on FileSystemException {
          // Windows may briefly retain the decoded file handle across test teardown.
        }
      });
      final pngBytes = base64Decode(
        'iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAYAAACp8Z5+AAAAEklEQVR4nGPQqDjxHxkzkC4AAATHJnG6i6VgAAAAAElFTkSuQmCC',
      );
      final wpA = File('${tempDir.path}/a.png')..writeAsBytesSync(pngBytes);
      final wpB = File('${tempDir.path}/b.png')..writeAsBytesSync(pngBytes);

      final resolved = LunaThemeResolver.resolve(
        lunaDefaultAppearance.copyWith(
          surfaceStyle: 'standard',
          themeMode: 'dark',
          chatBgImagePath: wpA.path,
        ),
        platformBrightness: Brightness.dark,
      );

      Widget buildFeed(String wallpaperPath, Size size) => MaterialApp(
        home: MediaQuery(
          data: MediaQueryData(size: size, devicePixelRatio: 2.0),
          child: LunaPrismHost(
            resolved: resolved,
            child: Scaffold(
              body: SizedBox.fromSize(
                size: size,
                child: LunaBackdropStyle(
                  solidColor: null,
                  adaptiveGlass: true,
                  wallpaperPath: wallpaperPath,
                  wallpaperFallbackColor: const Color(0x88000000),
                  child: LunaSoftScrollEdges.chat(
                    canvas: Colors.black,
                    bottomBarHeight: 56,
                    bottomBarMargin: 12,
                    hasWallpaper: true,
                    child: ListView(
                      children: const [
                        SizedBox(height: 1200, child: Text('壁纸消息内容')),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      );

      await tester.pumpWidget(buildFeed(wpA.path, const Size(400, 800)));
      final overlayPaint = find.descendant(
        of: find.byType(LunaSoftScrollEdges),
        matching: find.byType(CustomPaint),
      );
      for (int i = 0; i < 20 && overlayPaint.evaluate().isEmpty; i++) {
        await tester.runAsync(
          () => Future<void>.delayed(const Duration(milliseconds: 20)),
        );
        await tester.pump();
      }
      expect(find.byType(ShaderMask), findsNothing);
      expect(find.byType(LunaSoftEdgePass), findsNothing);
      expect(find.byType(LunaSoftScrollEdges), findsOneWidget);
      expect(overlayPaint, findsWidgets);

      await tester.pumpWidget(buildFeed(wpB.path, const Size(360, 740)));
      for (int i = 0; i < 20 && overlayPaint.evaluate().isEmpty; i++) {
        await tester.runAsync(
          () => Future<void>.delayed(const Duration(milliseconds: 20)),
        );
        await tester.pump();
      }
      expect(find.byType(ShaderMask), findsNothing);
      expect(overlayPaint, findsWidgets);
      expect(tester.takeException(), isNull);
      await tester.pumpWidget(const SizedBox.shrink());
      await tester.pump();
    },
  );

  testWidgets(
    'Canvas text over chat wallpaper stays high-contrast light in Light mode',
    (WidgetTester tester) async {
      final lightTheme = LunaThemeResolver.resolve(
        lunaDefaultAppearance.copyWith(themeMode: 'light'),
        platformBrightness: Brightness.light,
      );
      await tester.pumpWidget(
        MaterialApp(
          home: LunaPrismHost(
            resolved: lightTheme,
            child: Scaffold(
              body: LunaBackdropStyle(
                solidColor: null,
                adaptiveGlass: true,
                child: LunaChatFeed(
                  conversationId: 'group_wall',
                  firstUnreadMessageId: 'm1',
                  groupSpeakerFor: (_) => (name: '阿泽', avatarPath: ''),
                  messages: const [
                    LunaChatMessage(
                      id: 'sys',
                      sender: LunaMessageSender.ai,
                      text: '你拍了拍阿泽',
                      isSystemEvent: true,
                    ),
                    LunaChatMessage(
                      id: 'm1',
                      sender: LunaMessageSender.ai,
                      senderCardId: 'ze',
                      senderName: '阿泽',
                      text: '早安',
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final Text speaker = tester.widget<Text>(find.text('阿泽'));
      final Text notice = tester.widget<Text>(find.text('你拍了拍阿泽'));
      final Text unread = tester.widget<Text>(find.text('以下为新消息'));

      expect(speaker.style!.color!.computeLuminance(), greaterThan(0.7));
      expect(notice.style!.color!.computeLuminance(), greaterThan(0.7));
      expect(unread.style!.color!.computeLuminance(), greaterThan(0.7));
    },
  );

  testWidgets(
    'LunaGlassSwitch delegates to prism_ui Switch with identical toggle behavior',
    (WidgetTester tester) async {
      bool value = false;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StatefulBuilder(
              builder: (context, setState) => Center(
                child: LunaGlassSwitch(
                  value: value,
                  semanticsLabel: '主动发消息',
                  onChanged: (next) => setState(() => value = next),
                ),
              ),
            ),
          ),
        ),
      );

      expect(find.byType(LunaPrismSwitch), findsOneWidget);
      expect(find.byType(prism.Switch), findsNothing);

      await tester.tap(find.byType(LunaGlassSwitch));
      await tester.pumpAndSettle();
      expect(value, isTrue);

      final prev = LunaRustBridge.appearanceConfig.value;
      addTearDown(() => LunaRustBridge.appearanceConfig.value = prev);
      LunaRustBridge.appearanceConfig.value = prev.copyWith(
        surfaceStyle: 'liquid_glass',
      );
      await tester.pumpWidget(
        LunaThemeScope(
          resolved: LunaThemeResolver.resolve(
            LunaRustBridge.appearanceConfig.value,
            platformBrightness: Brightness.light,
          ),
          child: MaterialApp(
            home: Scaffold(
              body: Center(
                child: LunaGlassSwitch(
                  value: value,
                  semanticsLabel: '主动发消息',
                  onChanged: (next) => value = next,
                ),
              ),
            ),
          ),
        ),
      );
      expect(find.byType(prism.Switch), findsOneWidget);
    },
  );

  testWidgets(
    'Floating toast stays intact when departing sub-page disposes and auto-dismisses cleanly',
    (WidgetTester tester) async {
      late BuildContext homeContext;
      await tester.pumpWidget(
        MaterialApp(
          home: Builder(
            builder: (context) {
              homeContext = context;
              return const Scaffold(body: Center(child: Text('Home')));
            },
          ),
        ),
      );
      final popFuture = Navigator.of(homeContext).push<bool>(
        LunaGlassPageRoute<bool>(
          builder: (_) => const _DisposingSubPage(),
        ),
      );
      await tester.pumpAndSettle();

      // Pop with result and immediately show a floating toast on home, mirroring
      // PersonaScreen -> LunaHomePage._createRole().
      Navigator.of(homeContext).pop(true);
      final created = await popFuture;
      expect(created, isTrue);
      showLunaToast(homeContext, '已添加角色', anchor: LunaToastAnchor.floating);

      // Let the departing LunaGlassPageRoute finish exit & call dismissLunaToast()
      // inside its dispose() during finalizeTree().
      await tester.pump(const Duration(milliseconds: 500));
      expect(tester.takeException(), isNull);
      expect(find.text('已添加角色'), findsOneWidget);

      // Advance past the 2.1s hide timer + reverse spring animation.
      await tester.pump(const Duration(milliseconds: 2200));
      await tester.pumpAndSettle();
      expect(find.text('已添加角色'), findsNothing);
    },
  );
}

class _DisposingSubPage extends StatefulWidget {
  const _DisposingSubPage();

  @override
  State<_DisposingSubPage> createState() => _DisposingSubPageState();
}

class _DisposingSubPageState extends State<_DisposingSubPage> {
  @override
  void dispose() {
    dismissLunaToast();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) =>
      const Scaffold(body: Center(child: Text('SubPage')));
}
