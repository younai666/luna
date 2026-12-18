import 'dart:async';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/luna_home_page.dart';
import 'package:luna/screens/character_memory_screen.dart';
import 'package:luna/screens/customize_screen.dart';
import 'package:luna/screens/luna_diagnostics_screen.dart';
import 'package:luna/screens/moments_screen.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/screens/proactive_settings_screen.dart';
import 'package:luna/screens/role_settings_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/moments.dart';
import 'package:luna/src/rust/api/play.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/screens/play_screen.dart';
import 'package:luna/src/rust/api/provider_config.dart' show PersonaLibraryDto;
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_prism_localizations.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_glass_text_editor.dart';
import 'package:luna/widgets/luna_surface.dart';

import 'support/moment_drafts_fixture.dart';

Widget _wrap(Widget child) {
  final resolved = LunaThemeResolver.resolve(
    LunaRustBridge.appearanceConfig.value,
    platformBrightness: Brightness.light,
  );
  return MaterialApp(
    localizationsDelegates: lunaLocalizationsDelegates,
    supportedLocales: const <Locale>[Locale('zh'), Locale('en')],
    theme: resolved.materialTheme,
    builder: (context, inner) =>
        LunaPrismHost(resolved: resolved, child: inner ?? const SizedBox()),
    home: child,
  );
}

class _MomentsApi extends MomentDraftsFixture {
  int nicknameReads = 0;
  @override
  Future<String> crateApiGroupChatGetUserNickname() async {
    nicknameReads++;
    return '小满';
  }

  @override
  Future<String> crateApiGroupChatGetUserGender() async => '';

  Completer<List<MomentDto>>? firstPage;
  Completer<void>? pending;
  bool failPublish = false;
  MomentDto? published;
  bool liked = false;
  final requests = <int?>[];
  @override
  Future<List<MomentDto>> crateApiMomentsMomentsBefore({int? before}) async {
    requests.add(before);
    if (firstPage case final pending?) return pending.future;
    return [
      if (before == null) ?published,
      for (var id in [8, 5])
        if (before == null || id < before)
          MomentDto(
            id: id,
            author: '',
            body: '动态$id',
            hasPhoto: false,
            createdMs: 1000,
            liked: liked && id == 5,
            comments: const [],
          ),
    ];
  }

  @override
  Future<MomentDto?> crateApiMomentsChangeMoment({
    required int id,
    required bool delete,
  }) async {
    expect(id, 5);
    expect(delete, isFalse);
    await pending?.future;
    liked = !liked;
    return MomentDto(
      id: id,
      author: '',
      body: '动态$id',
      hasPhoto: false,
      createdMs: 1000,
      liked: liked,
      comments: const [],
    );
  }

  @override
  Future<MomentDto> crateApiMomentsPublishMoment({
    required String body,
    Uint8List? photo,
  }) async {
    if (failPublish) throw StateError('test write failure');
    drafts.remove((null, null, photo != null));
    return published = MomentDto(
      id: 9,
      author: '',
      body: body,
      hasPhoto: false,
      createdMs: 2000,
      liked: false,
      comments: const [],
    );
  }
}

class _UnavailableMomentsApi extends _MomentsApi {
  @override
  Future<List<MomentDto>> crateApiMomentsMomentsBefore({int? before}) {
    if (requests.isEmpty) {
      requests.add(before);
      throw StateError('storage not ready');
    }
    return super.crateApiMomentsMomentsBefore(before: before);
  }
}

class _PlayApi extends RustLibApi {
  final calls = <List<String>>[];
  PlayDto? saved;
  bool fail = false;

  @override
  Future<List<PlayHeadDto>> crateApiPlayListPlays() async => [?saved?.head];

  @override
  Future<PlayDto> crateApiPlayLoadPlay({required int id}) async => saved!;

  @override
  Future<PlayDto> crateApiPlayRunPlay({
    int? id,
    required int revision,
    required bool encounter,
    required List<String> cast,
    required String text,
    required bool direction,
  }) async {
    calls.add(cast);
    if (fail) throw '网络失败';
    return saved = PlayDto(
      head: PlayHeadDto(
        id: 1,
        revision: revision + 1,
        encounter: encounter,
        title: encounter ? '小徐：几点了？' : '旧钟',
      ),
      cast: cast,
      lines: [
        const PlayLineDto(speaker: '', name: '', text: '雨停了', at: 10),
        const PlayLineDto(speaker: 'a', name: '小徐', text: '几点了？', at: 12),
        if (!encounter)
          const PlayLineDto(speaker: 'b', name: '小田', text: '十二点', at: 13),
      ],
    );
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  testWidgets(
    'first chat model setup hides tuning until requested and fits compact screens',
    (tester) async {
      tester.view.physicalSize = const Size(320, 800);
      tester.view.devicePixelRatio = 1;
      tester.platformDispatcher.textScaleFactorTestValue = 1.3;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);
      addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
      addTearDown(LunaRustBridge.useMockMemoryApi(_MomentsApi()));
      await tester.pumpWidget(
        _wrap(const TextModelConfigScreen(fromChat: true)),
      );
      await tester.pumpAndSettle();
      expect(find.text('连接聊天模型'), findsOneWidget);
      expect(find.text('思考强度'), findsNothing);
      expect(find.text('上下文长度'), findsNothing);
      await tester.tap(find.text('高级设置'));
      await tester.pumpAndSettle();
      expect(find.text('思考强度'), findsOneWidget);
      expect(find.text('上下文长度'), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );
  setUp(() {
    LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
      surfaceStyle: 'standard',
      chatBgImagePath: '',
      settingsBgImagePath: '',
    );
  });

  testWidgets(
    'Encounter begins inline, reopening is free and failure restores text',
    (tester) async {
      final api = _PlayApi();
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      await tester.pumpWidget(_wrap(const PlayScreen()));
      await tester.pumpAndSettle();
      expect(api.calls, isEmpty);
      await tester.tap(find.text('打个招呼'));
      await tester.pumpAndSettle();
      expect(find.text('小徐：几点了？'), findsOneWidget);
      expect(find.text('小剧场！'), findsOneWidget);
      await tester.tap(find.text('回一句'));
      await tester.pumpAndSettle();
      expect(api.calls, hasLength(1));
      expect(find.text('雨停了'), findsOneWidget);
      api.fail = true;
      await tester.enterText(find.byType(TextField), '刚刚十二点。');
      await tester.pump();
      await tester.tap(find.text('发送'));
      await tester.pumpAndSettle();
      expect(api.calls, hasLength(2));
      expect(
        tester.widget<TextField>(find.byType(TextField)).controller!.text,
        '刚刚十二点。',
      );
      await tester.pumpWidget(const SizedBox());
    },
  );

  testWidgets('Inline cast, pause, resume and finish never run an extra act', (
    tester,
  ) async {
    final original = LunaRustBridge.personaLibrary.value;
    addTearDown(() => LunaRustBridge.personaLibrary.value = original);
    final other = await LunaRustBridge.createCharacterCardEntry(name: '小田');
    final api = _PlayApi();
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
    await tester.pumpWidget(_wrap(const PlayScreen()));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Luna'));
    await tester.tap(find.text('小田'));
    await tester.pump();
    await tester.tap(find.text('开演'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 600));
    expect(api.calls.single, [original.cards.first.id, other.id]);
    await tester.tap(find.text('暂停'));
    await tester.pump(const Duration(seconds: 4));
    expect(find.text('十二点'), findsNothing);
    await tester.tap(find.text('继续'));
    await tester.pump(const Duration(milliseconds: 1250));
    expect(find.text('几点了？'), findsOneWidget);
    await tester.tap(find.text('看完本幕'));
    await tester.pumpAndSettle();
    expect(find.text('十二点'), findsOneWidget);
    expect(find.text('下一幕'), findsOneWidget);
    expect(api.calls, hasLength(1));
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets(
    'a synchronous first read failure allows retry without a toast during init',
    (tester) async {
      final api = _UnavailableMomentsApi();
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      await tester.pumpWidget(_wrap(const MomentsScreen()));
      await tester.pumpAndSettle();
      expect(find.text('分享第一条动态'), findsNothing);
      await tester.tap(find.text('重新加载'));
      await tester.pumpAndSettle();
      expect(find.text('动态8'), findsOneWidget);
      expect(api.requests, [null, null]);
    },
  );

  testWidgets('Moments waits for a confirmed empty first page', (tester) async {
    final page = Completer<List<MomentDto>>();
    final api = _MomentsApi()..firstPage = page;
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
    await tester.pumpWidget(_wrap(const MomentsScreen()));
    await tester.pump(const Duration(milliseconds: 100));
    expect(find.text('分享第一条动态'), findsNothing);
    page.complete([]);
    await tester.pumpAndSettle();
    expect(find.text('分享第一条动态'), findsOneWidget);
  });

  testWidgets('Moments retains its timeline throughout tab transitions', (
    tester,
  ) async {
    final api = _MomentsApi();
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
    await tester.pumpWidget(_wrap(const LunaHomePage()));
    await tester.pumpAndSettle();
    final feed = find.byType(MomentsScreen, skipOffstage: false);
    final state = tester.state(feed);
    for (final key in [
      LunaHomePage.tabMomentsKey,
      LunaHomePage.tabLunaKey,
      LunaHomePage.tabMomentsKey,
      LunaHomePage.tabMeKey,
      LunaHomePage.tabMomentsKey,
    ]) {
      await tester.tap(find.byKey(key));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 50));
      expect(tester.state(feed), same(state));
      expect(find.text('分享第一条动态'), findsNothing);
      await tester.pumpAndSettle();
      expect(tester.state(feed), same(state));
      if (key == LunaHomePage.tabMomentsKey) {
        expect(find.text('动态8'), findsOneWidget);
        expect(find.text('小满'), findsNWidgets(2));
      }
    }
    expect(api.nicknameReads, 1);
    expect(api.requests, [null]);
  });

  testWidgets('Like uses the committed row without re-reading the timeline', (
    tester,
  ) async {
    final api = _MomentsApi();
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
    await tester.pumpWidget(_wrap(const MomentsScreen()));
    await tester.pumpAndSettle();
    expect(find.text('动态8'), findsOneWidget);
    await tester.tap(find.byTooltip('喜欢').last);
    await tester.pumpAndSettle();
    expect(api.requests, [null]);
    expect(find.byTooltip('取消喜欢'), findsOneWidget);
    expect(find.text('动态8'), findsOneWidget);
  });

  testWidgets('Pending likes are scoped and roll back on a failed write', (
    tester,
  ) async {
    final api = _MomentsApi()..pending = Completer<void>();
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
    await tester.pumpWidget(_wrap(const MomentsScreen()));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('喜欢').last);
    await tester.pump();
    expect(find.byTooltip('取消喜欢'), findsOneWidget);
    final buttons = tester.widgetList<IconButton>(find.byType(IconButton));
    expect(buttons.singleWhere((b) => b.tooltip == '喜欢').onPressed, isNotNull);
    expect(buttons.singleWhere((b) => b.tooltip == '取消喜欢').onPressed, isNull);
    api.pending!.completeError(StateError('test rollback'));
    await tester.pumpAndSettle();
    expect(find.byTooltip('喜欢'), findsNWidgets(2));
    expect(api.requests, [null]);
  });

  testWidgets(
    'an old refresh cannot erase a post submitted from an open editor',
    (tester) async {
      final api = _MomentsApi();
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      await tester.pumpWidget(_wrap(const MomentsScreen()));
      await tester.pumpAndSettle();
      await tester.tap(find.byTooltip('发布动态'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('发文字'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byType(TextField), '刷新时提交');
      final library = LunaRustBridge.personaLibrary;
      final old = library.value;
      addTearDown(() => library.value = old);
      final stale = api.firstPage = Completer<List<MomentDto>>();
      library.value = PersonaLibraryDto(
        activeCardId: old.activeCardId,
        cards: [...old.cards],
      );
      await tester.pump();
      expect(api.requests, [null, null]);
      await tester.tap(find.text('发布'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 450));
      await tester.pump();
      expect(api.published, isNotNull);
      api.firstPage = null;
      stale.complete([]);
      await tester.pumpAndSettle();
      expect(find.text('刷新时提交'), findsOneWidget);
      expect(find.text('动态8'), findsOneWidget);
      expect(api.requests, [null, null, null]);
    },
  );

  testWidgets(
    'Moments flushes on pause and restores drafts across screen disposal',
    (tester) async {
      final api = _MomentsApi();
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      Future<void> open() async {
        await tester.pumpWidget(_wrap(const MomentsScreen()));
        await tester.pumpAndSettle();
        await tester.tap(find.byTooltip('发布动态'));
        await tester.pumpAndSettle();
        await tester.tap(find.text('发文字'));
        await tester.pumpAndSettle();
      }

      await open();
      await tester.enterText(find.byType(TextField), '明天见');
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
      await tester.pump();
      expect(api.drafts[(null, null, false)]?.body, '明天见');
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      await tester.enterText(find.byType(TextField), '明天见呀');
      await tester.tap(find.text('取消'));
      await tester.pumpAndSettle();
      await tester.pumpWidget(const SizedBox());
      await open();
      expect(
        tester.widget<TextField>(find.byType(TextField)).controller!.text,
        '明天见呀',
      );
      await tester.tap(find.text('发布'));
      await tester.pumpAndSettle();
      expect(api.drafts, isEmpty);
    },
  );

  testWidgets(
    'Failed publish keeps the draft, success clears it without a page fetch',
    (tester) async {
      final api = _MomentsApi()..failPublish = true;
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      await tester.pumpWidget(_wrap(const MomentsScreen()));
      await tester.pumpAndSettle();
      Future<void> compose() async {
        await tester.tap(find.byTooltip('发布动态'));
        await tester.pumpAndSettle();
        await tester.tap(find.text('发文字'));
        await tester.pumpAndSettle();
      }

      await compose();
      await tester.enterText(find.byType(TextField), '下雨啦');
      await tester.pump();
      await tester.tap(find.text('发布'));
      await tester.pumpAndSettle();
      api.failPublish = false;
      await compose();
      expect(
        tester.widget<TextField>(find.byType(TextField)).controller!.text,
        '下雨啦',
      );
      await tester.tap(find.text('发布'));
      await tester.pumpAndSettle();
      expect(find.text('下雨啦'), findsOneWidget);
      expect(api.requests, [null]);
      await compose();
      expect(
        tester.widget<TextField>(find.byType(TextField)).controller!.text,
        isEmpty,
      );
    },
  );

  testWidgets(
    'U4 secondary screens render zero LiquidGlassBackdrop in standard Material You mode',
    (WidgetTester tester) async {
      final screens = <Widget>[
        const MomentsScreen(),
        const RoleSettingsScreen(cardId: 'default_luna'),
        const PersonaCollectionScreen(),
        const MemoryCollectionScreen(),
        const PersonaScreen(isCreating: true),
        const CustomizeScreen(cardId: 'default_luna'),
        const TextModelConfigScreen(cardId: 'default_luna'),
        const ProactiveSettingsScreen(),
        const LunaDiagnosticsScreen(),
      ];

      for (final screen in screens) {
        await tester.pumpWidget(_wrap(screen));
        await tester.pumpAndSettle();
        expect(
          find.byType(LiquidGlassBackdrop),
          findsNothing,
          reason:
              '${screen.runtimeType} should use zero shader in standard mode',
        );
      }
    },
  );

  testWidgets(
    'U4 dialogs use LunaSurface + prism.PressSurface in standard mode and preserve liquid_glass',
    (WidgetTester tester) async {
      bool? destructiveResult;
      String? editedText;

      await tester.pumpWidget(
        _wrap(
          Scaffold(
            body: Builder(
              builder: (context) => Column(
                children: [
                  TextButton(
                    onPressed: () async {
                      destructiveResult = await showLunaDestructiveConfirmation(
                        context,
                        title: '删除测试？',
                        message: '测试提示',
                        confirmLabel: '确认删除',
                      );
                    },
                    child: const Text('open_destructive'),
                  ),
                  TextButton(
                    onPressed: () async {
                      editedText = await showLunaGlassTextEditor(
                        context,
                        title: '编辑名称',
                        initialText: 'Luna',
                        limit: 20,
                      );
                    },
                    child: const Text('open_editor'),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.text('open_destructive'));
      await tester.pumpAndSettle();
      expect(find.byType(LiquidGlassBackdrop), findsNothing);
      expect(find.byType(LunaSurface), findsOneWidget);
      await tester.tap(find.widgetWithText(prism.PressSurface, '确认删除'));
      await tester.pumpAndSettle();
      expect(destructiveResult, isTrue);

      await tester.tap(find.text('open_editor'));
      await tester.pumpAndSettle();
      expect(find.byType(LiquidGlassBackdrop), findsNothing);
      expect(find.byType(LunaSurface), findsOneWidget);
      await tester.enterText(find.byType(TextField), 'Luna U4');
      await tester.tap(find.widgetWithText(prism.PressSurface, '保存'));
      await tester.pumpAndSettle();
      expect(editedText, 'Luna U4');
    },
  );

  testWidgets(
    'MemoryCollectionScreen popping back from CharacterMemoryScreen triggers no async setState error',
    (WidgetTester tester) async {
      await tester.pumpWidget(_wrap(const MemoryCollectionScreen()));
      await tester.pumpAndSettle();

      await tester.tap(find.text('Luna'));
      await tester.pumpAndSettle();
      expect(find.byKey(CharacterMemoryScreen.screenKey), findsOneWidget);

      await tester.tap(find.byKey(CharacterMemoryScreen.backButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('luna_memory_collection')), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );
}
