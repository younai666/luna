import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/appearance_screen.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_reply_excerpt.dart';
import 'package:luna/widgets/luna_top_status_pill.dart';

const _retired = AppearanceConfigDto(
  presetId: 'midnight_ocean',
  accentColor: 0xFFF973A8,
  chatBgColor: 0xFF070F1E,
  chatBgImagePath: '',
  settingsBgColor: 0xFF071714,
  settingsBgImagePath: '',
  userBubbleColor: 0xFF22518D,
  aiBubbleColor: 0xFF254452,
);

const _plane = Key('luna_color_palette_plane');
const _apply = Key('luna_color_palette_apply');
const _preview = Key('luna_appearance_chat_preview');

class _AppearanceApi extends Fake implements RustLibApi {
  _AppearanceApi(this.persisted);

  AppearanceConfigDto persisted;
  final writes = <AppearanceConfigDto>[];

  @override
  AppearanceConfigDto crateApiProviderConfigLoadAppearanceConfig() => persisted;

  @override
  Future<AppearanceConfigDto> crateApiProviderConfigSaveAppearanceConfig({
    required AppearanceConfigDto config,
  }) async {
    writes.add(config);
    return persisted = config;
  }
}

Future<_AppearanceApi> _setup(
  WidgetTester tester,
  AppearanceConfigDto initial,
) async {
  final api = _AppearanceApi(initial);
  addTearDown(LunaRustBridge.useMockMemoryApi(api));
  final notifier = LunaRustBridge.appearanceConfig;
  final original = notifier.value;
  notifier.value = initial;
  addTearDown(() => notifier.value = original);
  await tester.binding.setSurfaceSize(const Size(420, 930));
  addTearDown(() => tester.binding.setSurfaceSize(null));
  return api;
}

Future<void> _pump(WidgetTester tester, Widget home) async {
  await tester.pumpWidget(MaterialApp(theme: buildLunaTheme(), home: home));
  await tester.pumpAndSettle();
}

Finder _choice(String field, [int? color]) =>
    find.byKey(ValueKey('${field}_${color ?? 'custom'}'));

Future<void> _tap(WidgetTester tester, Finder finder) async {
  await tester.ensureVisible(finder);
  await tester.pumpAndSettle();
  await tester.tap(finder);
  await tester.pumpAndSettle();
}

Future<void> _waitForWallpapers(WidgetTester tester, int count) async {
  final wallpapers = find.byType(LunaCoverFileImage);
  await tester.runAsync(() async {
    final stopwatch = Stopwatch()..start();
    while (wallpapers.evaluate().length != count &&
        stopwatch.elapsed < const Duration(seconds: 3)) {
      await Future<void>.delayed(const Duration(milliseconds: 10));
      await tester.pump();
    }
  });
  await tester.pumpAndSettle();
  expect(wallpapers, findsNWidgets(count));
}

Color _pageBackground(WidgetTester tester) {
  final backing = tester.widget<AnimatedContainer>(
    find
        .descendant(
          of: find.byType(LunaPageBackdrop),
          matching: find.byType(AnimatedContainer),
        )
        .first,
  );
  return (backing.decoration as BoxDecoration).color!;
}

Brightness _systemIcons(WidgetTester tester) => tester
    .widget<AnnotatedRegion<SystemUiOverlayStyle>>(
      find.byType(AnnotatedRegion<SystemUiOverlayStyle>).last,
    )
    .value
    .statusBarIconBrightness!;

Color _fill(WidgetTester tester, Finder finder) =>
    (tester.widget<Container>(finder).decoration as BoxDecoration).color!;

bool _selected(WidgetTester tester, Finder finder) => tester
    .widget<Semantics>(
      find.descendant(of: finder, matching: find.byType(Semantics)).first,
    )
    .properties
    .selected!;

double _contrast(Color foreground, Color background) {
  final a = Color.alphaBlend(foreground, background).computeLuminance();
  final b = background.computeLuminance();
  return (math.max(a, b) + 0.05) / (math.min(a, b) + 0.05);
}

void main() {
  testWidgets('status pill resizes while the group is still typing', (
    tester,
  ) async {
    final semantics = tester.ensureSemantics();
    String? typing = '林晚 正在输入';
    late StateSetter update;
    await tester.pumpWidget(
      MaterialApp(
        home: StatefulBuilder(
          builder: (context, setState) {
            update = setState;
            return Center(
              child: LunaTopStatusLiquidPill(
                displayName: '橡树群',
                isTyping: typing != null,
                typingText: typing,
                accentColor: Theme.of(context).colorScheme.primary,
              ),
            );
          },
        ),
      ),
    );
    final pill = find.byType(LunaTopStatusLiquidPill);
    final singleWidth = tester.getSize(pill).width;
    update(() => typing = '林晚等2人正在输入');
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 70));
    expect(tester.getSize(pill).width, greaterThan(singleWidth));
    expect(find.bySemanticsLabel('林晚等2人正在输入'), findsOneWidget);
    expect(find.text('林晚 正在输入'), findsOneWidget);

    final long = '${List.filled(20, '很长的昵称').join()}等4人正在输入';
    update(() => typing = long);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 900));
    expect(tester.getSize(pill).width, 236.0);
    expect(find.text(long), findsOneWidget);
    expect(find.bySemanticsLabel(long), findsOneWidget);
    expect(tester.takeException(), isNull);
    update(() => typing = null);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 80));
    expect(tester.getSize(pill).width, lessThan(236.0));
    await tester.pump(const Duration(milliseconds: 900));
    expect(find.text('橡树群'), findsOneWidget);
    expect(find.text(long), findsNothing);
    semantics.dispose();
  });

  testWidgets('status pill width follows live system text scaling', (
    tester,
  ) async {
    var scaler = TextScaler.noScaling;
    late StateSetter rebuild;
    await tester.pumpWidget(
      MaterialApp(
        home: StatefulBuilder(
          builder: (context, setState) {
            rebuild = setState;
            return MediaQuery(
              data: MediaQuery.of(context).copyWith(textScaler: scaler),
              child: const Center(
                child: LunaTopStatusLiquidPill(
                  displayName: 'My Luna',
                  isTyping: true,
                  accentColor: LunaColors.sakuraPink,
                  maxWidth: 300,
                ),
              ),
            );
          },
        ),
      ),
    );
    final pill = find.byType(LunaTopStatusLiquidPill);
    final originalWidth = tester.getSize(pill).width;
    rebuild(() => scaler = TextScaler.linear(2));
    await tester.pump();
    expect(tester.getSize(pill).width, greaterThan(originalWidth));
    expect(find.text(LunaTopStatusLiquidPill.typingLabel), findsOneWidget);
  });

  test('opaque custom fills choose at least 4.5:1 text contrast', () {
    for (var gray = 0; gray < 256; gray++) {
      final fill = Color.fromARGB(255, gray, gray, gray);
      expect(
        _contrast(LunaColors.onFill(fill), fill),
        greaterThanOrEqualTo(4.5),
      );
    }
    expect(lunaDefaultAppearance.chatBgColor, LunaColors.warmIvoryArgb);
    expect(lunaDefaultAppearance.settingsBgColor, LunaColors.warmIvoryArgb);
    expect(
      lunaDefaultAppearance.userBubbleColor,
      LunaColors.defaultUserBubbleArgb,
    );
    expect(lunaDefaultAppearance.aiBubbleColor, LunaColors.defaultAiBubbleArgb);
  });

  testWidgets(
    'appearance preview matches the enabled send button in both themes',
    (tester) async {
      await _setup(tester, lunaDefaultAppearance);
      final draft = TextEditingController(text: '草稿');
      addTearDown(draft.dispose);

      final face = find.byType(LunaSendButtonFace);
      final arrow = find.descendant(of: face, matching: find.byType(LunaGlyph));
      final circle = find.descendant(
        of: face,
        matching: find.byWidgetPredicate(
          (widget) =>
              widget is Container &&
              widget.decoration is BoxDecoration &&
              (widget.decoration! as BoxDecoration).shape == BoxShape.circle,
        ),
      );

      for (final (chatColor, settingsColor, arrowColor) in [
        (LunaColors.warmIvoryArgb, 0xFF000000, LunaColors.pureBlack),
        (0xFF000000, LunaColors.warmIvoryArgb, LunaColors.pureBlack),
      ]) {
        LunaRustBridge.appearanceConfig.value = AppearanceConfigDto(
          presetId: lunaDefaultAppearance.presetId,
          accentColor: lunaDefaultAppearance.accentColor,
          chatBgColor: chatColor,
          chatBgImagePath: '',
          settingsBgColor: settingsColor,
          settingsBgImagePath: '',
          userBubbleColor: lunaDefaultAppearance.userBubbleColor,
          aiBubbleColor: lunaDefaultAppearance.aiBubbleColor,
        );
        await _pump(tester, const AppearanceScreen());
        final previewCircle = tester.widget<Container>(circle).decoration;
        final previewArrow = tester.widget<LunaGlyph>(arrow);
        expect(tester.getSize(circle), const Size.square(40));
        expect(tester.getSize(arrow), const Size.square(18));
        expect(tester.getCenter(arrow), tester.getCenter(circle));
        expect(previewArrow.color, arrowColor);

        await _pump(
          tester,
          Scaffold(
            body: LunaPageBackdrop(
              isChat: true,
              child: Align(
                alignment: Alignment.bottomCenter,
                child: LiquidGlassInputBar(controller: draft, onSend: (_) {}),
              ),
            ),
          ),
        );
        final composerArrow = tester.widget<LunaGlyph>(arrow);
        expect(tester.widget<Container>(circle).decoration, previewCircle);
        expect(tester.getSize(circle), const Size.square(40));
        expect(tester.getSize(arrow), const Size.square(18));
        expect(tester.getCenter(arrow), tester.getCenter(circle));
        expect(composerArrow.drawsSameGlyph(previewArrow), isTrue);
        expect(composerArrow.color, previewArrow.color);
      }
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );

  testWidgets(
    'presets, custom preview and gallery persist through the same appearance session',
    (tester) async {
      final api = await _setup(tester, lunaDefaultAppearance);
      await _pump(tester, const AppearanceScreen());

      expect(find.text('全局配色'), findsNothing);
      for (final (field, count) in [
        ('accent', 7),
        ('chatBackground', 2),
        ('homeBackground', 2),
        ('userBubble', 3),
        ('aiBubble', 3),
      ]) {
        expect(
          find.byWidgetPredicate((widget) {
            final key = widget.key;
            return key is ValueKey<String> &&
                key.value.startsWith('${field}_') &&
                !key.value.endsWith('_custom');
          }),
          findsNWidgets(count),
        );
      }
      final dark = LunaColors.defaultBackgroundArgb;
      final ivory = LunaColors.warmIvoryArgb;
      expect(_selected(tester, _choice('chatBackground', ivory)), isTrue);
      expect(_pageBackground(tester), Color(ivory));
      expect(_systemIcons(tester), Brightness.dark);

      await _tap(tester, _choice('chatBackground', dark));
      expect(api.persisted.chatBgColor, dark);
      expect(_pageBackground(tester), Color(ivory));
      await _tap(tester, _choice('homeBackground', dark));
      expect(_pageBackground(tester), Color(dark));
      expect(_systemIcons(tester), Brightness.light);
      expect(
        tester.widget<Text>(find.text('外观')).style!.color,
        LunaColors.pureWhite,
      );
      expect(_selected(tester, _choice('homeBackground', dark)), isTrue);
      expect(api.writes.length, 2);
      expect(api.persisted.chatBgColor, dark);

      await _tap(tester, _choice('accent'));
      final accentPlane = find.byKey(_plane);
      await tester.tapAt(tester.getTopLeft(accentPlane) + const Offset(41, 36));
      await tester.pumpAndSettle();
      final previewAccent = tester
          .widget<LunaSendButtonFace>(find.byType(LunaSendButtonFace))
          .accent;
      expect(previewAccent, isNot(Color(lunaDefaultAppearance.accentColor)));
      expect(api.writes, hasLength(2));
      await _tap(tester, find.byKey(_apply));
      expect(api.persisted.accentColor, previewAccent.toARGB32());
      expect(api.persisted.chatBgColor, dark);

      // Simulate restoring a palette from the previous version.
      final notifier = LunaRustBridge.appearanceConfig;
      api.persisted = _retired;
      api.writes.clear();
      notifier.value = _retired;
      await tester.pumpAndSettle();

      for (final field in [
        'chatBackground',
        'homeBackground',
        'userBubble',
        'aiBubble',
      ]) {
        expect(_selected(tester, _choice(field)), isTrue, reason: field);
        await _tap(tester, _choice(field));
        expect(find.byKey(_plane), findsOneWidget);
        await tester.tapAt(
          tester.getTopLeft(find.byKey(_plane)) + const Offset(9, 6),
        );
        await tester.pumpAndSettle();
        if (field == 'chatBackground') {
          final draft = tester.widget<ColoredBox>(find.byKey(_preview)).color;
          expect(draft, isNot(Color(_retired.chatBgColor)));
        } else if (field == 'homeBackground') {
          expect(
            find.byKey(const Key('luna_appearance_home_preview')),
            findsOneWidget,
          );
          expect(
            _pageBackground(tester),
            isNot(Color(_retired.settingsBgColor)),
          );
          expect(_systemIcons(tester), Brightness.dark);
        } else {
          final preview = _fill(
            tester,
            find.byKey(
              Key(
                'luna_appearance_${field == 'userBubble' ? 'user' : 'ai'}_preview',
              ),
            ),
          );
          expect(LunaColors.isLight(preview), isTrue);
        }
        expect(api.writes, isEmpty);
        expect(notifier.value, _retired);
        await tester.binding.handlePopRoute();
        await tester.pumpAndSettle();
        expect(api.writes, isEmpty);
        expect(_pageBackground(tester), Color(_retired.settingsBgColor));
        expect(find.byKey(_plane), findsNothing);
      }

      await _tap(tester, _choice('aiBubble'));
      final plane = find.byKey(_plane);
      await tester.dragFrom(
        tester.getTopLeft(plane) + const Offset(20, 25),
        const Offset(37, -18),
      );
      await tester.pumpAndSettle();
      final draft = _fill(
        tester,
        find.byKey(const Key('luna_appearance_ai_preview')),
      );
      expect(draft.toARGB32(), isNot(_retired.aiBubbleColor));
      await _tap(tester, find.byKey(_apply));
      expect(api.writes, hasLength(1));
      expect(api.persisted.aiBubbleColor, draft.toARGB32());
      expect(api.persisted.chatBgColor, _retired.chatBgColor);
      expect(api.persisted.userBubbleColor, _retired.userBubbleColor);
      expect(_selected(tester, _choice('aiBubble')), isTrue);

      final path = File('assets/icon/luna_icon.webp').absolute.path;
      final prior = AppearanceConfigDto(
        presetId: _retired.presetId,
        accentColor: _retired.accentColor,
        chatBgColor: LunaColors.warmIvoryArgb,
        chatBgImagePath: path,
        settingsBgColor: LunaColors.warmIvoryArgb,
        settingsBgImagePath: path,
        userBubbleColor: _retired.userBubbleColor,
        aiBubbleColor: _retired.aiBubbleColor,
      );
      api.persisted = prior;
      api.writes.clear();
      notifier.value = prior;
      await tester.pumpAndSettle();
      await _waitForWallpapers(tester, 2);
      expect(find.text('更换图片'), findsNWidgets(2));
      expect(_systemIcons(tester), Brightness.light);

      await _tap(tester, _choice('chatBackground'));
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(api.writes, isEmpty);
      await _waitForWallpapers(tester, 2);

      await _tap(tester, _choice('accent', 0xFF4FD1C5));
      expect(api.persisted.chatBgImagePath, path);
      expect(api.persisted.settingsBgImagePath, path);
      await _tap(tester, _choice('homeBackground', LunaColors.warmIvoryArgb));
      expect(api.persisted.chatBgImagePath, path);
      expect(api.persisted.settingsBgImagePath, isEmpty);
      expect(find.byType(LunaCoverFileImage), findsOneWidget);
      expect(_systemIcons(tester), Brightness.dark);

      // Exercise the actual photo picker and vault calls using a valid image.
      const media = MethodChannel('com.luna.luna/media');
      const vault = MethodChannel('com.luna.luna/vault');
      final messenger = tester.binding.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(media, (call) async {
        expect(call.method, 'pickPhoto');
        return {'path': path, 'name': 'luna_icon.webp'};
      });
      messenger.setMockMethodCallHandler(vault, (call) async {
        expect(call.method, 'persistBackgroundImage');
        expect(call.arguments, {'sourcePath': path, 'slot': 'settings'});
        return path;
      });
      addTearDown(() {
        messenger.setMockMethodCallHandler(media, null);
        messenger.setMockMethodCallHandler(vault, null);
      });
      await _tap(tester, find.byKey(AppearanceScreen.homeBgImageButtonKey));
      expect(api.persisted.settingsBgImagePath, path);
      expect(api.persisted.chatBgImagePath, path);
      await _waitForWallpapers(tester, 2);
      expect(_systemIcons(tester), Brightness.light);
    },
  );

  testWidgets(
    'settings rows, chat status and composer use foregrounds for any light solid',
    (tester) async {
      const paleMint = 0xFFD9F2E2;
      final api = await _setup(tester, lunaDefaultAppearance);
      await _pump(tester, const SettingsScreen());
      expect(
        tester.widget<Text>(find.text('外观')).style!.color,
        LunaColors.ivoryForeground,
      );

      final notifier = LunaRustBridge.appearanceConfig;
      for (final light in [LunaColors.warmIvoryArgb, paleMint]) {
        notifier.value = AppearanceConfigDto(
          presetId: api.persisted.presetId,
          accentColor: api.persisted.accentColor,
          chatBgColor: light,
          chatBgImagePath: '',
          settingsBgColor: light,
          settingsBgImagePath: '',
          userBubbleColor: api.persisted.userBubbleColor,
          aiBubbleColor: api.persisted.aiBubbleColor,
        );
        await _pump(tester, const SettingsScreen());
        final settingsText = find.text('外观');
        expect(
          tester.widget<Text>(settingsText).style!.color,
          LunaColors.ivoryForeground,
        );
        expect(
          LunaBackdropStyle.glassToneOf(tester.element(settingsText)),
          LunaGlassTone.light,
        );
        expect(_systemIcons(tester), Brightness.dark);
        await _pump(
          tester,
          const Scaffold(
            body: LunaPageBackdrop(
              isChat: true,
              child: Column(
                children: [
                  LunaTopStatusLiquidPill(
                    displayName: '白榆',
                    isTyping: false,
                    accentColor: LunaColors.sakuraPink,
                  ),
                  LiquidGlassInputBar(),
                ],
              ),
            ),
          ),
        );
        expect(
          tester.widget<Text>(find.text('白榆')).style!.color,
          LunaColors.ivoryForeground,
        );
        expect(
          tester.widget<TextField>(find.byType(TextField)).style!.color,
          LunaColors.ivoryForeground,
        );
        expect(_systemIcons(tester), Brightness.dark);
      }
    },
  );

  testWidgets(
    'light fallback glass is pale and still samples the backing color',
    (tester) async {
      const boundary = Key('light_glass_test_boundary');
      Future<Color> sample(Color backing) async {
        await _pump(
          tester,
          Scaffold(
            body: RepaintBoundary(
              key: boundary,
              child: LunaBackdropStyle(
                solidColor: backing,
                child: ColoredBox(
                  color: backing,
                  child: const Center(
                    child: LiquidGlassCard(
                      child: SizedBox(width: 140, height: 75),
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
        final render = tester.renderObject<RenderRepaintBoundary>(
          find.byKey(boundary),
        );
        return (await tester.runAsync(() async {
          final image = await render.toImage();
          final data = (await image.toByteData(
            format: ui.ImageByteFormat.rawRgba,
          ))!;
          final index =
              (image.width * (image.height ~/ 2) + image.width ~/ 2) * 4;
          final color = Color.fromARGB(
            data.getUint8(index + 3),
            data.getUint8(index),
            data.getUint8(index + 1),
            data.getUint8(index + 2),
          );
          image.dispose();
          return color;
        }))!;
      }

      final ivoryBacking = Color(LunaColors.warmIvoryArgb);
      const mintBacking = Color(0xFFD9F2E2);
      final ivoryGlass = await sample(ivoryBacking);
      final mintGlass = await sample(mintBacking);
      expect(
        ivoryGlass.computeLuminance(),
        greaterThan(ivoryBacking.computeLuminance()),
      );
      expect(
        mintGlass.computeLuminance(),
        greaterThan(mintBacking.computeLuminance()),
      );
      expect(ivoryGlass, isNot(mintGlass));
      expect(_contrast(LunaColors.ivoryForeground, ivoryGlass), greaterThan(7));
    },
  );

  testWidgets('a glass backdrop repaints in an unscoped scroll view', (
    tester,
  ) async {
    final controller = ScrollController();
    addTearDown(controller.dispose);
    int paints = 0;
    await _pump(
      tester,
      Scaffold(
        body: SingleChildScrollView(
          controller: controller,
          child: Column(
            children: [
              const SizedBox(height: 100),
              RepaintBoundary(
                child: LiquidGlassBackdrop(
                  shader: null,
                  dpr: 1,
                  geometryBuilder: (size) {
                    paints++;
                    return LiquidGlassGeometry(
                      barRect: Offset.zero & size,
                      barRadius: 20,
                    );
                  },
                  child: const SizedBox(width: 140, height: 75),
                ),
              ),
              const SizedBox(height: 800),
            ],
          ),
        ),
      ),
    );
    expect(paints, greaterThan(0));
    final initialPaints = paints;

    controller.jumpTo(40);
    await tester.pump();

    expect(paints, greaterThan(initialPaints));
  });

  testWidgets('chat message and quote text follow their actual bubble fill', (
    tester,
  ) async {
    await _setup(tester, _retired);
    const userMessage = LunaChatMessage(
      id: 'user',
      sender: LunaMessageSender.user,
      text: '今晚听雨。',
    );
    const aiMessage = LunaChatMessage(
      id: 'ai',
      sender: LunaMessageSender.ai,
      text: '好呀，我在。',
      replyToMessageId: 'user',
    );
    await _pump(
      tester,
      const Scaffold(
        body: LunaPageBackdrop(
          isChat: true,
          child: LunaChatFeed(
            conversationId: 'chat',
            messages: [userMessage, aiMessage],
          ),
        ),
      ),
    );

    final user = find.byKey(LunaChatFeed.userBubbleKey(userMessage.id));
    final ai = find.byKey(LunaChatFeed.aiBubbleKey(aiMessage.id));
    final userText = find.descendant(
      of: user,
      matching: find.text(userMessage.text),
    );
    final aiText = find.text(aiMessage.text);
    final quote = find.byType(LunaReplyExcerpt);
    void checkContrast() {
      expect(
        _contrast(
          tester.widget<Text>(userText).style!.color!,
          _fill(tester, user),
        ),
        greaterThanOrEqualTo(4.5),
      );
      expect(
        _contrast(tester.widget<Text>(aiText).style!.color!, _fill(tester, ai)),
        greaterThanOrEqualTo(4.5),
      );
      final quoteText = tester
          .widget<Text>(find.descendant(of: quote, matching: find.byType(Text)))
          .style!
          .color!;
      final quoteDecoration =
          tester
                  .widget<DecoratedBox>(
                    find
                        .ancestor(
                          of: quote,
                          matching: find.byType(DecoratedBox),
                        )
                        .first,
                  )
                  .decoration
              as BoxDecoration;
      expect(
        _contrast(
          quoteText,
          Color.alphaBlend(quoteDecoration.color!, _fill(tester, ai)),
        ),
        greaterThanOrEqualTo(4.5),
      );
    }

    checkContrast();
    const userFill = 0xFFFFE9ED;
    const aiFill = 0xFF777777;
    LunaRustBridge.appearanceConfig.value = const AppearanceConfigDto(
      presetId: 'custom_colors',
      accentColor: 0xFFF973A8,
      chatBgColor: 0xFF070F1E,
      chatBgImagePath: '',
      settingsBgColor: 0xFF071714,
      settingsBgImagePath: '',
      userBubbleColor: userFill,
      aiBubbleColor: aiFill,
    );
    await tester.pumpAndSettle();
    expect(_fill(tester, user), const Color(userFill));
    expect(_fill(tester, ai), const Color(aiFill));
    expect(tester.widget<Text>(userText).style!.color, LunaColors.pureBlack);
    checkContrast();
  });
}
