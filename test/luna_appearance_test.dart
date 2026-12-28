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
import 'package:luna/theme/luna_monet.dart';
import 'package:luna/theme/luna_prism_localizations.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_cover_file_image.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_reply_excerpt.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_top_status_pill.dart';
import 'package:luna/widgets/luna_wallpaper_availability.dart';
import 'package:luna/theme/luna_prism.dart' as prism;

const _allCustomMask =
    LunaCustomColorBit.accent |
    LunaCustomColorBit.chatBg |
    LunaCustomColorBit.homeBg |
    LunaCustomColorBit.userBubble |
    LunaCustomColorBit.aiBubble;

const _retired = AppearanceConfigDto(
  presetId: 'midnight_ocean',
  accentColor: 0xFFF973A8,
  chatBgColor: 0xFF070F1E,
  chatBgImagePath: '',
  settingsBgColor: 0xFF071714,
  settingsBgImagePath: '',
  userBubbleColor: 0xFF22518D,
  aiBubbleColor: 0xFF254452,
  surfaceStyle: 'standard',
  themeMode: 'dark',
  pureBlack: false,
  colorStyle: 'vivid',
  monetEnabled: true,
  homeWallpaperSeed: 0,
  chatWallpaperSeed: 0,
  customColorMask: _allCustomMask,
  messageFontSize: 16,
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

Future<void> _pump(
  WidgetTester tester,
  Widget home, {
  Brightness platformBrightness = Brightness.light,
}) async {
  tester.platformDispatcher.platformBrightnessTestValue = platformBrightness;
  addTearDown(tester.platformDispatcher.clearPlatformBrightnessTestValue);
  await tester.pumpWidget(
    ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (BuildContext context, AppearanceConfigDto config, _) {
        final LunaResolvedTheme resolved = LunaThemeResolver.resolve(
          config,
          platformBrightness: platformBrightness,
          systemAccent: LunaMonetService.systemAccent.value,
        );
        return MaterialApp(
          theme: resolved.materialTheme,
          darkTheme: resolved.materialTheme,
          themeMode: resolved.themeMode,
          localizationsDelegates: lunaLocalizationsDelegates,
          builder: (BuildContext context, Widget? child) => LunaPrismHost(
            resolved: resolved,
            child: child ?? const SizedBox.shrink(),
          ),
          home: home,
        );
      },
    ),
  );
  await tester.pumpAndSettle();
}

Finder _choice(String field, [int? color]) =>
    find.byKey(ValueKey('${field}_${color ?? 'custom'}'));

Future<void> _ensureBuilt(WidgetTester tester, Finder finder) async {
  if (finder.evaluate().isNotEmpty) return;
  final scrollable = find.byType(Scrollable).first;
  try {
    await tester.scrollUntilVisible(finder, 240, scrollable: scrollable);
  } catch (_) {
    await tester.scrollUntilVisible(finder, -240, scrollable: scrollable);
  }
  await tester.pumpAndSettle();
}

Future<void> _tap(WidgetTester tester, Finder finder) async {
  await _ensureBuilt(tester, finder);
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

Color _fill(WidgetTester tester, Finder finder) {
  final Widget widget = tester.widget(finder);
  if (widget is AnimatedContainer) {
    return (widget.decoration! as BoxDecoration).color!;
  }
  return ((widget as Container).decoration! as BoxDecoration).color!;
}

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
  test('wallpaper contrast follows visible cover and local variation', () {
    LunaWallpaperLight sample(
      int Function(int x, int y) gray, {
      double aspect = 1,
    }) {
      final pixels = Uint8List(48 * 48 * 4);
      for (var i = 0; i < 48 * 48; i++) {
        final value = gray(i % 48, i ~/ 48);
        pixels.fillRange(i * 4, i * 4 + 3, value);
        pixels[i * 4 + 3] = 255;
      }
      return LunaWallpaperLight.fromPixels(
        pixels,
        aspect,
        const Size(400, 800),
        Colors.black,
      );
    }

    final bright = sample((x, y) => x >= 18 && x < 30 ? 255 : 0, aspect: 2);
    expect(bright.light, isTrue);
    expect(bright.scrim.colors.first.a, lessThan(.1));
    final dark = sample((x, y) => 15);
    expect(dark.light, isFalse);
    expect(dark.scrim.colors.last.a, lessThan(.1));
    final split = sample((x, y) => y < 16 ? 255 : 10);
    expect(split.light, isFalse);
    expect(split.scrim.colors.first.a, greaterThan(split.scrim.colors.last.a));
    expect(
      _contrast(
        LunaColors.primaryText,
        Color.alphaBlend(split.scrim.colors.first, Colors.white),
      ),
      greaterThan(4.5),
    );
    final busy = sample((x, y) => x.isEven ? 255 : 0);
    expect(
      busy.scrim.colors.first.a,
      greaterThan(sample((x, y) => 128).scrim.colors.first.a),
    );
  });

  testWidgets(
    'chat wallpaper changes ink without replacing the chat or changing custom fills',
    (tester) async {
      final dir = Directory.systemTemp.createTempSync('luna_light_');
      addTearDown(() => dir.deleteSync(recursive: true));
      final file = File('${dir.path}/light.png');
      await tester.runAsync(() async {
        final recorder = ui.PictureRecorder();
        ui.Canvas(recorder).drawColor(Colors.white, BlendMode.src);
        final picture = recorder.endRecording();
        final image = await picture.toImage(128, 96);
        final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
        await file.writeAsBytes(bytes!.buffer.asUint8List());
        image.dispose();
        picture.dispose();
      });
      const key = Key('wallpaper_child');
      Future<void> show(String path) => tester.pumpWidget(
        MaterialApp(
          home: LunaPageBackdrop(
            preview: _retired.copyWith(
              chatBgImagePath: path,
              surfaceStyle: 'liquid_glass',
            ),
            isChat: true,
            child: const SizedBox(key: key),
          ),
        ),
      );
      await show(file.path);
      final child = tester.element(find.byKey(key));
      await _waitForWallpapers(tester, 1);
      expect(LunaBackdropStyle.hasWallpaperOf(child), isTrue);
      expect(
        LunaBackdropStyle.pageForegroundOf(child),
        LunaColors.ivoryForeground,
      );
      expect(LunaBackdropStyle.glassToneOf(child), LunaGlassTone.light);
      expect(_systemIcons(tester), Brightness.dark);
      expect(
        LunaThemeScope.of(child).userBubbleColor.toARGB32(),
        _retired.userBubbleColor,
      );
      await show('${file.path}.missing');
      await _waitForWallpapers(tester, 0);
      expect(tester.element(find.byKey(key)), same(child));
      expect(LunaBackdropStyle.hasWallpaperOf(child), isFalse);
      expect(_systemIcons(tester), Brightness.light);
    },
  );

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
        LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
          chatBgColor: chatColor,
          chatBgImagePath: '',
          settingsBgColor: settingsColor,
          settingsBgImagePath: '',
          customColorMask:
              LunaCustomColorBit.accent |
              LunaCustomColorBit.chatBg |
              LunaCustomColorBit.homeBg,
        );
        await _pump(tester, const AppearanceScreen());
        final previewCircle = tester.widget<Container>(circle).decoration;
        final previewArrow = tester.widget<LunaGlyph>(arrow);
        expect(tester.getSize(circle), const Size.square(40));
        expect(tester.getSize(arrow), const Size.square(21));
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
        expect(tester.getSize(arrow), const Size.square(21));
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
      final api = await _setup(
        tester,
        lunaDefaultAppearance.copyWith(
          customColorMask:
              LunaCustomColorBit.chatBg | LunaCustomColorBit.homeBg,
        ),
      );
      await _pump(tester, const AppearanceScreen());

      expect(find.text('全局配色'), findsNothing);
      for (final (field, count) in [
        ('accent', 7),
        ('chatBackground', 2),
        ('homeBackground', 2),
        ('userBubble', 3),
        ('aiBubble', 3),
      ]) {
        await tester.scrollUntilVisible(
          _choice(field),
          240,
          scrollable: find.byType(Scrollable).first,
        );
        await tester.pumpAndSettle();
        expect(
          find.byWidgetPredicate((widget) {
            final key = widget.key;
            return key is ValueKey<String> &&
                key.value.startsWith('${field}_') &&
                !key.value.endsWith('_custom') &&
                !key.value.endsWith('_follow_auto');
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
      final Color darkTitleColor =
          tester.widget<Text>(find.text('主题')).style!.color!;
      expect(LunaColors.isLight(darkTitleColor), isTrue);
      expect(_contrast(darkTitleColor, Color(dark)), greaterThan(12));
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
        await _ensureBuilt(tester, _choice(field));
        expect(_selected(tester, _choice(field)), isTrue, reason: field);
        await _tap(tester, _choice(field));
        expect(find.byKey(_plane), findsOneWidget);
        await tester.tapAt(
          tester.getTopLeft(find.byKey(_plane)) + const Offset(9, 6),
        );
        await tester.pumpAndSettle();
        if (field == 'chatBackground') {
          final draft = _fill(tester, find.byKey(_preview));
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
      await _ensureBuilt(tester, _choice('aiBubble'));
      expect(_selected(tester, _choice('aiBubble')), isTrue);

      final path = File('assets/icon/luna_icon.webp').absolute.path;
      final prior = _retired.copyWith(
        chatBgColor: LunaColors.warmIvoryArgb,
        chatBgImagePath: path,
        settingsBgColor: LunaColors.warmIvoryArgb,
        settingsBgImagePath: path,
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
      await tester.runAsync(() async {
        final stopwatch = Stopwatch()..start();
        while (api.persisted.homeWallpaperSeed == 0 &&
            stopwatch.elapsed < const Duration(seconds: 3)) {
          await Future<void>.delayed(const Duration(milliseconds: 10));
          await tester.pump();
        }
      });
      await tester.pumpAndSettle();
      expect(api.persisted.homeWallpaperSeed, isNot(0));
      expect(_systemIcons(tester), Brightness.light);
    },
  );

  testWidgets(
    'settings rows, chat status and composer use foregrounds for any light solid',
    (tester) async {
      const paleMint = 0xFFD9F2E2;
      final api = await _setup(
        tester,
        lunaDefaultAppearance.copyWith(
          surfaceStyle: 'liquid_glass',
          customColorMask:
              LunaCustomColorBit.chatBg | LunaCustomColorBit.homeBg,
        ),
      );
      await _pump(tester, const SettingsScreen());
      expect(
        tester.widget<Text>(find.text('主题')).style!.color,
        LunaColors.ivoryForeground,
      );

      final notifier = LunaRustBridge.appearanceConfig;
      for (final light in [LunaColors.warmIvoryArgb, paleMint]) {
        notifier.value = api.persisted.copyWith(
          chatBgColor: light,
          chatBgImagePath: '',
          settingsBgColor: light,
          settingsBgImagePath: '',
          customColorMask:
              LunaCustomColorBit.chatBg | LunaCustomColorBit.homeBg,
        );
        await _pump(tester, const SettingsScreen());
        final settingsText = find.text('主题');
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
      await _setup(
        tester,
        lunaDefaultAppearance.copyWith(surfaceStyle: 'liquid_glass'),
      );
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

  testWidgets(
    'message size previews while dragging and saves once on release',
    (tester) async {
      final api = await _setup(tester, lunaDefaultAppearance);
      await _pump(tester, const AppearanceScreen());
      final slider = find.byKey(AppearanceScreen.messageSizeKey);
      await _ensureBuilt(tester, slider);
      await tester.ensureVisible(slider);
      await tester.pumpAndSettle();
      final preview = find.byKey(const Key('luna_appearance_user_preview'));
      final initial = tester.getSize(preview);
      final input = find.text('发一条消息…');
      final inputHeight = tester.getSize(input).height;
      final drag = await tester.startGesture(tester.getCenter(slider));
      await drag.moveBy(const Offset(180, 0));
      await tester.pumpAndSettle();
      expect(tester.widget<Slider>(slider).value, 22);
      expect(tester.getSize(preview).height, greaterThan(initial.height));
      expect(tester.getSize(preview).width, greaterThan(initial.width));
      expect(tester.getSize(input).height, inputHeight);
      expect(api.writes, isEmpty);
      await drag.up();
      await tester.pumpAndSettle();
      expect(
        api.writes.single,
        lunaDefaultAppearance.copyWith(messageFontSize: 22),
      );
      await _tap(tester, find.byKey(AppearanceScreen.resetButtonKey));
      expect(api.persisted.messageFontSize, 16);
    },
  );

  for (final group in [false, true]) {
    testWidgets('message size reflows live bubbles and quotes (group=$group)', (
      tester,
    ) async {
      await _setup(tester, lunaDefaultAppearance);
      tester.platformDispatcher.textScaleFactorTestValue = 1.35;
      addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
      tester.view.devicePixelRatio = 2;
      tester.view.physicalSize = const Size(640, 1440);
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      await tester.binding.setSurfaceSize(const Size(320, 720));
      const user = LunaChatMessage(
        id: 'short',
        sender: LunaMessageSender.user,
        text: '你好',
      );
      const ai = LunaChatMessage(
        id: 'long',
        sender: LunaMessageSender.ai,
        text: '一段 **加粗文字** 和 `inline code`，在较窄的屏幕上也要自然换行。',
        replyToMessageId: 'short',
      );
      await _pump(
        tester,
        Scaffold(
          body: LunaChatFeed(
            conversationId: 'size-test',
            messages: const [user, ai],
            groupSpeakerFor: group
                ? (_) => (name: 'Luna', avatarPath: '')
                : null,
          ),
        ),
      );
      final short = find.byKey(LunaChatFeed.userBubbleKey(user.id));
      final long = find.byKey(LunaChatFeed.aiBubbleKey(ai.id));
      final text = find.descendant(of: short, matching: find.text(user.text));
      final quote = find.byType(LunaReplyExcerpt);
      final original = tester.getSize(short);
      final longHeight = tester.getSize(long).height;
      for (final size in [22, 12, 16]) {
        LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
          messageFontSize: size,
        );
        await tester.pumpAndSettle();
        expect(tester.widget<Text>(text).style!.fontSize, size);
        expect(tester.widget<LunaReplyExcerpt>(quote).fontSize, 13 * size / 16);
        final resized = tester.getSize(short);
        if (size == 16) {
          expect(resized, original);
        } else {
          expect(resized.width.compareTo(original.width), size.compareTo(16));
          expect(resized.height.compareTo(original.height), size.compareTo(16));
          expect(
            tester.getSize(long).height.compareTo(longHeight),
            size.compareTo(16),
          );
        }
        expect(tester.getSize(long).width, lessThanOrEqualTo(320 * .78));
        expect(tester.takeException(), isNull);
      }
    });
  }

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
    LunaRustBridge.appearanceConfig.value = _retired.copyWith(
      presetId: 'custom_colors',
      userBubbleColor: userFill,
      aiBubbleColor: aiFill,
      customColorMask: _allCustomMask,
    );
    await tester.pumpAndSettle();
    expect(_fill(tester, user), const Color(userFill));
    expect(_fill(tester, ai), const Color(aiFill));
    expect(tester.widget<Text>(userText).style!.color, LunaColors.pureBlack);
    checkContrast();
  });

  group('U1 prism_ui theme resolver, dual-source Monet, surfaces and glyphs', () {
    test('defaults to standard Material You with Monet and system brightness', () {
      expect(lunaDefaultAppearance.surfaceStyle, 'standard');
      expect(lunaDefaultAppearance.themeMode, 'system');
      expect(lunaDefaultAppearance.pureBlack, isFalse);
      expect(lunaDefaultAppearance.colorStyle, 'vivid');
      expect(lunaDefaultAppearance.monetEnabled, isTrue);

      final light = LunaThemeResolver.resolve(
        lunaDefaultAppearance,
        platformBrightness: Brightness.light,
      );
      final dark = LunaThemeResolver.resolve(
        lunaDefaultAppearance,
        platformBrightness: Brightness.dark,
      );
      expect(light.isDark, isFalse);
      expect(light.isLiquidGlass, isFalse);
      expect(light.monetSource, LunaMonetSource.fallback);
      expect(dark.isDark, isTrue);
      expect(dark.homeBackgroundColor, isNot(LunaColors.pureBlack));
    });

    test('pure black applies only in dark mode and prioritizes wallpaper > system > fallback', () {
      const systemSeed = Color(0xFF2196F3);
      const wallpaperSeed = 0xFF4CAF50;

      final pureBlackDark = LunaThemeResolver.resolve(
        lunaDefaultAppearance.copyWith(themeMode: 'dark', pureBlack: true),
        platformBrightness: Brightness.light,
        systemAccent: systemSeed,
      );
      expect(pureBlackDark.pureBlack, isTrue);
      expect(pureBlackDark.homeBackgroundColor, LunaColors.pureBlack);
      expect(pureBlackDark.monetSource, LunaMonetSource.system);
      expect(pureBlackDark.seedColor, systemSeed);

      final pureBlackLight = LunaThemeResolver.resolve(
        lunaDefaultAppearance.copyWith(themeMode: 'light', pureBlack: true),
        platformBrightness: Brightness.dark,
        systemAccent: systemSeed,
      );
      expect(pureBlackLight.pureBlack, isFalse);
      expect(pureBlackLight.isDark, isFalse);

      final wallpaperResolved = LunaThemeResolver.resolve(
        lunaDefaultAppearance.copyWith(homeWallpaperSeed: wallpaperSeed),
        platformBrightness: Brightness.dark,
        systemAccent: systemSeed,
      );
      expect(wallpaperResolved.monetSource, LunaMonetSource.wallpaper);
      expect(wallpaperResolved.seedColor, const Color(wallpaperSeed));

      final monetOff = LunaThemeResolver.resolve(
        lunaDefaultAppearance.copyWith(
          monetEnabled: false,
          homeWallpaperSeed: wallpaperSeed,
        ),
        platformBrightness: Brightness.dark,
        systemAccent: systemSeed,
      );
      expect(monetOff.monetSource, LunaMonetSource.fallback);
      expect(monetOff.seedColor, LunaColors.sakuraPink);
    });

    test('manual accent leaves default surfaces and bubbles unchanged', () {
      const accent = Color(0xFF4FD1C5);
      for (final monet in [false, true]) {
        final config = lunaDefaultAppearance.copyWith(monetEnabled: monet);
        for (final brightness in Brightness.values) {
          final base = LunaThemeResolver.resolve(
            config,
            platformBrightness: brightness,
          );
          final changed = LunaThemeResolver.resolve(
            config.copyWith(
              accentColor: accent.toARGB32(),
              customColorMask: LunaCustomColorBit.accent,
            ),
            platformBrightness: brightness,
          );
          expect(changed.accentColor, accent);
          expect(changed.prismTheme.colorScheme.primary, accent);
          expect(changed.prismTheme.elevatedColorScheme!.primary, accent);
          expect(changed.prismScheme.onPrimary, LunaColors.onFill(accent));
          expect(changed.materialTheme.colorScheme.primary, accent);
          expect(
            changed.materialTheme.colorScheme.surfaceTint,
            base.materialTheme.colorScheme.surfaceTint,
          );
          final selectionSurface = brightness == Brightness.light
              ? changed.materialTheme.colorScheme.surfaceContainerLowest
              : changed.materialTheme.colorScheme.surfaceContainerHigh;
          final expectedCursor = LunaColors.accentOnFill(
            accent,
            selectionSurface,
          );
          expect(
            changed.materialTheme.textSelectionTheme.cursorColor,
            expectedCursor,
          );
          expect(
            changed.materialTheme.textSelectionTheme.selectionHandleColor,
            expectedCursor,
          );
          expect(
            changed.materialTheme.textSelectionTheme.selectionColor,
            expectedCursor.withAlpha(0x45),
          );
          expect(changed.seedColor, base.seedColor);
          expect(changed.homeBackgroundColor, base.homeBackgroundColor);
          expect(changed.chatBackgroundColor, base.chatBackgroundColor);
          expect(changed.userBubbleColor, base.userBubbleColor);
          expect(changed.aiBubbleColor, base.aiBubbleColor);
        }
      }
    });

    test('text selection cursor and handle stay legible for extreme accents', () {
      double contrast(Color a, Color b) {
        final l1 = a.computeLuminance();
        final l2 = b.computeLuminance();
        final hi = l1 > l2 ? l1 : l2;
        final lo = l1 > l2 ? l2 : l1;
        return (hi + 0.05) / (lo + 0.05);
      }

      for (final accent in const [
        Color(0xFFFFFFFF),
        Color(0xFF000000),
        LunaColors.sakuraPink,
      ]) {
        for (final brightness in Brightness.values) {
          final resolved = LunaThemeResolver.resolve(
            lunaDefaultAppearance.copyWith(
              accentColor: accent.toARGB32(),
              customColorMask: LunaCustomColorBit.accent,
            ),
            platformBrightness: brightness,
          );
          // Primary accent stays untouched for buttons/swatches.
          expect(resolved.accentColor, accent);
          expect(resolved.prismScheme.primary, accent);

          final selection = resolved.materialTheme.textSelectionTheme;
          final surface = brightness == Brightness.light
              ? resolved.materialTheme.colorScheme.surfaceContainerLowest
              : resolved.materialTheme.colorScheme.surfaceContainerHigh;
          expect(selection.cursorColor, isNotNull);
          expect(selection.selectionHandleColor, selection.cursorColor);
          expect(selection.selectionColor, selection.cursorColor!.withAlpha(0x45));
          expect(
            contrast(selection.cursorColor!, surface),
            greaterThanOrEqualTo(4.5),
            reason: 'accent=$accent brightness=$brightness surface=$surface',
          );
        }
      }

      final whiteLight = LunaThemeResolver.resolve(
        lunaDefaultAppearance.copyWith(
          accentColor: 0xFFFFFFFF,
          customColorMask: LunaCustomColorBit.accent,
        ),
        platformBrightness: Brightness.light,
      );
      expect(
        whiteLight.materialTheme.textSelectionTheme.cursorColor,
        isNot(const Color(0xFFFFFFFF)),
      );
      final whiteDark = LunaThemeResolver.resolve(
        lunaDefaultAppearance.copyWith(
          accentColor: 0xFFFFFFFF,
          customColorMask: LunaCustomColorBit.accent,
        ),
        platformBrightness: Brightness.dark,
      );
      expect(
        whiteDark.materialTheme.textSelectionTheme.cursorColor,
        const Color(0xFFFFFFFF),
      );
    });

    test('manual overrides win over Monet and restore cleanly when cleared', () {
      const systemSeed = Color(0xFF2196F3);
      final auto = LunaThemeResolver.resolve(
        lunaDefaultAppearance,
        platformBrightness: Brightness.dark,
        systemAccent: systemSeed,
      );
      final overridden = LunaThemeResolver.resolve(
        lunaDefaultAppearance.copyWith(
          accentColor: 0xFFFF8A65,
          userBubbleColor: 0xFF793043,
          customColorMask:
              LunaCustomColorBit.accent | LunaCustomColorBit.userBubble,
        ),
        platformBrightness: Brightness.dark,
        systemAccent: systemSeed,
      );
      expect(overridden.accentColor, const Color(0xFFFF8A65));
      expect(overridden.userBubbleColor, const Color(0xFF793043));
      expect(overridden.aiBubbleColor, auto.aiBubbleColor);

      final vivid = LunaThemeResolver.previewScheme(
        seedColor: systemSeed,
        brightness: Brightness.dark,
        style: prism.ColorStyle.vivid,
      );
      final mono = LunaThemeResolver.previewScheme(
        seedColor: systemSeed,
        brightness: Brightness.dark,
        style: prism.ColorStyle.monochrome,
      );
      expect(vivid.primary, isNot(mono.primary));
    });

    testWidgets('LunaSurface avoids shader backdrop in standard mode and enables glass on demand', (
      tester,
    ) async {
      await _setup(tester, lunaDefaultAppearance);
      await _pump(
        tester,
        Scaffold(
          body: Center(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                const LunaSurface(child: SizedBox(width: 120, height: 60)),
                LunaSurface(
                  onTap: () {},
                  child: const SizedBox(width: 120, height: 60),
                ),
              ],
            ),
          ),
        ),
      );
      expect(find.byType(prism.PressSurface), findsOneWidget);
      expect(find.byType(LiquidGlassBackdrop), findsNothing);

      LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
        surfaceStyle: 'liquid_glass',
      );
      await tester.pumpAndSettle();
      expect(find.byType(LiquidGlassCard), findsNWidgets(2));
    });

    testWidgets('momentsTab glyph uses unified sakura smooth glyph renderer', (
      tester,
    ) async {
      await _pump(
        tester,
        const Scaffold(
          body: Center(child: LunaGlyph.momentsTab(size: 24, filled: true)),
        ),
      );
      final icon = tester.widget<LunaSmoothGlyphIcon>(
        find.byType(LunaSmoothGlyphIcon),
      );
      expect(identical(icon.glyph, LunaGlyphs.sakura), isTrue);
      expect(icon.fill, 1.0);
    });

    testWidgets('theme screen toggles mode, OLED pure black, surface style, Monet, ColorStyle and reset', (
      tester,
    ) async {
      LunaMonetService.systemAccent.value = const Color(0xFF3F7DFF);
      addTearDown(() => LunaMonetService.systemAccent.value = null);

      final api = await _setup(tester, lunaDefaultAppearance);
      await _pump(
        tester,
        const AppearanceScreen(),
        platformBrightness: Brightness.dark,
      );

      expect(find.text('主题'), findsOneWidget);
      expect(find.text('系统莫奈'), findsOneWidget);
      expect(find.text('深色模式下使用纯黑底色，更省电深邃'), findsNothing);
      expect(find.text('控制莫奈色阶的饱和度与渲染层次'), findsNothing);
      expect(find.byKey(AppearanceScreen.pureBlackSwitchKey), findsOneWidget);

      // Switch to Light -> OLED pure black row collapses away.
      await _tap(tester, find.byKey(AppearanceScreen.themeModeLightKey));
      expect(api.persisted.themeMode, 'light');
      expect(find.byKey(AppearanceScreen.pureBlackSwitchKey), findsNothing);

      // Switch to Dark -> OLED pure black re-expands and toggles.
      await _tap(tester, find.byKey(AppearanceScreen.themeModeDarkKey));
      expect(api.persisted.themeMode, 'dark');
      expect(find.byKey(AppearanceScreen.pureBlackSwitchKey), findsOneWidget);
      await _tap(tester, find.byKey(AppearanceScreen.pureBlackSwitchKey));
      expect(api.persisted.pureBlack, isTrue);
      expect(_pageBackground(tester), LunaColors.pureBlack);

      // Switch material style to Liquid Glass and back to Standard.
      await _tap(tester, find.byKey(AppearanceScreen.surfaceLiquidGlassKey));
      expect(api.persisted.surfaceStyle, 'liquid_glass');
      await _tap(tester, find.byKey(AppearanceScreen.surfaceStandardKey));
      expect(api.persisted.surfaceStyle, 'standard');

      // Open in-place morphing ColorStyle popup menu and pick '柔和'.
      await _tap(tester, find.byKey(AppearanceScreen.colorStyleButtonKey));
      expect(find.text('柔和'), findsOneWidget);
      await tester.tap(find.text('柔和'));
      await tester.pumpAndSettle();
      expect(api.persisted.colorStyle, 'soft');

      // Manual accent override shows '跟随莫奈' pill; tapping restores Monet.
      await _tap(tester, _choice('accent', 0xFF4FD1C5));
      expect(
        api.persisted.isCustomColor(LunaCustomColorBit.accent),
        isTrue,
      );
      final followAccent = find.byKey(const ValueKey('accent_follow_auto'));
      expect(followAccent, findsOneWidget);
      await _tap(tester, followAccent);
      expect(
        api.persisted.isCustomColor(LunaCustomColorBit.accent),
        isFalse,
      );

      // Toggle Monet off and verify source badge disappears cleanly.
      await _tap(tester, find.byKey(AppearanceScreen.monetSwitchKey));
      expect(api.persisted.monetEnabled, isFalse);
      expect(find.text('系统莫奈'), findsNothing);

      // Top reset button restores all defaults.
      await tester.tap(find.byKey(AppearanceScreen.resetButtonKey));
      await tester.pumpAndSettle();
      expect(api.persisted, lunaDefaultAppearance);
    });

    testWidgets('changing size with a manual accent skips the theme fade', (
      tester,
    ) async {
      Future<void> pump(int size, int accent) {
        final theme = LunaThemeResolver.resolve(
          lunaDefaultAppearance.copyWith(
            messageFontSize: size,
            accentColor: accent,
            customColorMask: LunaCustomColorBit.accent,
          ),
          platformBrightness: Brightness.light,
        );
        return tester.pumpWidget(
          MediaQuery(
            data: const MediaQueryData(size: Size(360, 740)),
            child: LunaThemeCrossFade(
              surfaceStyle: theme.surfaceStyle,
              prismTheme: theme.prismTheme,
              child: ColoredBox(color: theme.accentColor),
            ),
          ),
        );
      }

      await pump(16, 0xFF4FD1C5);
      await pump(22, 0xFF4FD1C5);
      expect(tester.binding.transientCallbackCount, 0);
      await pump(22, 0xFF5BB8FF);
      expect(tester.binding.transientCallbackCount, greaterThan(0));
      await tester.pumpAndSettle();
    });

    testWidgets('LunaPrismHost skips snapshot cross-fade when viewport size is zero', (
      tester,
    ) async {
      await _setup(tester, lunaDefaultAppearance);
      await tester.binding.setSurfaceSize(Size.zero);
      await _pump(
        tester,
        const Scaffold(body: SizedBox.shrink()),
        platformBrightness: Brightness.dark,
      );
      LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
        themeMode: 'light',
        surfaceStyle: 'liquid_glass',
      );
      await tester.pump();
      expect(tester.takeException(), isNull);
    });

    testWidgets(
      'cross-brightness custom backgrounds adapt tonal surfaces and foregrounds with >=4.5 contrast',
      (tester) async {
        LunaMonetService.systemAccent.value = const Color(0xFF6275AC);
        addTearDown(() => LunaMonetService.systemAccent.value = null);

        // Case 1: Light theme + custom Dark (#0D0C0B) home & chat backgrounds.
        await _setup(
          tester,
          lunaDefaultAppearance.copyWith(
            themeMode: 'light',
            settingsBgColor: LunaColors.defaultBackgroundArgb,
            chatBgColor: LunaColors.defaultBackgroundArgb,
            customColorMask:
                LunaCustomColorBit.homeBg | LunaCustomColorBit.chatBg,
          ),
        );
        await _pump(
          tester,
          const AppearanceScreen(),
          platformBrightness: Brightness.light,
        );
        final BuildContext monetRowCtx = tester.element(find.text('莫奈取色'));
        final prism.ColorScheme darkCanvasScheme =
            prism.Theme.of(monetRowCtx).colorScheme;
        expect(darkCanvasScheme.brightness, Brightness.dark);
        final Color darkCardFill = LunaSurface.tonalFillOf(
          monetRowCtx,
          level: prism.SurfaceLevel.card,
        );
        final Color monetTextColor =
            tester.widget<Text>(find.text('莫奈取色')).style!.color!;
        expect(
          _contrast(monetTextColor, darkCardFill),
          greaterThanOrEqualTo(4.5),
        );

        // Case 2: Dark OLED theme + custom Warm Ivory (#F4EBDD) home & chat backgrounds.
        LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
          themeMode: 'dark',
          pureBlack: true,
          settingsBgColor: LunaColors.warmIvoryArgb,
          chatBgColor: LunaColors.warmIvoryArgb,
          customColorMask:
              LunaCustomColorBit.homeBg | LunaCustomColorBit.chatBg,
        );
        await tester.pumpAndSettle();
        final BuildContext lightRowCtx = tester.element(find.text('莫奈取色'));
        final prism.ColorScheme lightCanvasScheme =
            prism.Theme.of(lightRowCtx).colorScheme;
        expect(lightCanvasScheme.brightness, Brightness.light);
        final Color lightCardFill = LunaSurface.tonalFillOf(
          lightRowCtx,
          level: prism.SurfaceLevel.card,
        );
        final Color lightMonetText =
            tester.widget<Text>(find.text('莫奈取色')).style!.color!;
        expect(
          _contrast(lightMonetText, lightCardFill),
          greaterThanOrEqualTo(4.5),
        );

        // Case 3: OLED pure black dark-surface accent labels remain WCAG >= 4.5 readable.
        LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
          themeMode: 'dark',
          pureBlack: true,
        );
        await tester.pumpAndSettle();
        final BuildContext darkBtnCtx = tester.element(
          find.byKey(AppearanceScreen.chatBgImageButtonKey),
        );
        final prism.ColorScheme oledScheme =
            prism.Theme.of(darkBtnCtx).colorScheme;
        expect(oledScheme.surface, LunaColors.pureBlack);
        for (final Color c in <Color>[
          oledScheme.surfaceContainer,
          oledScheme.surfaceContainerHigh,
          oledScheme.surfaceContainerHighest,
          oledScheme.outlineVariant,
        ]) {
          final int argb = c.toARGB32();
          final int r = (argb >> 16) & 0xFF;
          final int g = (argb >> 8) & 0xFF;
          final int b = argb & 0xFF;
          expect(r, g);
          expect(g, b);
        }
        expect(find.text('纯黑模式'), findsOneWidget);
        expect(find.text('OLED 纯黑'), findsNothing);
        final Color pillFill = prism.SurfaceLevel.block.colorOf(oledScheme);
        final Color albumLabelColor = tester
            .widget<Text>(
              find.descendant(
                of: find.byKey(AppearanceScreen.chatBgImageButtonKey),
                matching: find.text('相册图片'),
              ),
            )
            .style!
            .color!;
        expect(
          _contrast(albumLabelColor, pillFill),
          greaterThanOrEqualTo(4.5),
        );
      },
    );
  });
}
