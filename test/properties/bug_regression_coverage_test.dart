import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/luna_home_page.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/moments_screen.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/moments.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_prism_localizations.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_cute_controls.dart';

import '../support/moment_drafts_fixture.dart';
import 'property_harness.dart';

Widget _app(Widget home) {
  final resolved = LunaThemeResolver.resolve(
    lunaDefaultAppearance.copyWith(surfaceStyle: 'standard'),
    platformBrightness: Brightness.light,
  );
  return MaterialApp(
    locale: const Locale('zh', 'CN'),
    localizationsDelegates: lunaLocalizationsDelegates,
    supportedLocales: const <Locale>[Locale('zh', 'CN'), Locale('zh'), Locale('en')],
    theme: resolved.materialTheme,
    builder: (context, inner) =>
        LunaPrismHost(resolved: resolved, child: inner ?? const SizedBox()),
    home: home,
  );
}

class _EmptyMomentsApi extends MomentDraftsFixture {
  int reads = 0;

  @override
  Future<List<MomentDto>> crateApiMomentsMomentsBefore({int? before}) async {
    reads++;
    return const [];
  }

  @override
  Future<String> crateApiGroupChatGetUserNickname() async => '测试';

  @override
  Future<String> crateApiGroupChatGetUserGender() async => '';
}

class _PopDisposingPage extends StatefulWidget {
  const _PopDisposingPage();
  @override
  State<_PopDisposingPage> createState() => _PopDisposingPageState();
}

class _PopDisposingPageState extends State<_PopDisposingPage> {
  @override
  void dispose() {
    dismissLunaToast();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => const Scaffold(body: Text('child'));
}

void main() {
  setUp(() {
    LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
      surfaceStyle: 'standard',
      chatBgImagePath: '',
      settingsBgImagePath: '',
    );
  });

  group('Remaining BUG-D* contract & regression property tests', () {
    testWidgets('BUG-D06: Tab cross-fade preserves Element/State identity across random tab sequences', (tester) async {
      final api = _EmptyMomentsApi();
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      await tester.pumpWidget(_app(const LunaHomePage()));
      await tester.pumpAndSettle();

      final momentsFinder = find.byType(MomentsScreen, skipOffstage: false);
      expect(momentsFinder, findsNothing);
      expect(api.reads, 0);
      await tester.tap(find.byKey(LunaHomePage.tabMomentsKey));
      await tester.pumpAndSettle();
      final initialState = tester.state(momentsFinder);
      final keys = <Key>[
        LunaHomePage.tabLunaKey,
        LunaHomePage.tabMomentsKey,
        LunaHomePage.tabMeKey,
      ];
      final rng = PropertyRandom(0xBEEF2026);
      for (var i = 0; i < 15; i++) {
        final key = rng.pick(keys);
        await tester.tap(find.byKey(key));
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 60));
        expect(tester.state(momentsFinder), same(initialState));
        await tester.pumpAndSettle();
        expect(tester.state(momentsFinder), same(initialState));
      }
      expect(api.reads, 1);
    });

    testWidgets('BUG-D13: Silent hydration from empty to populated never replays entrances', (tester) async {
      final history = List<LunaChatMessage>.generate(
        6,
        (i) => LunaChatMessage(
          id: 'h_$i',
          sender: i.isEven ? LunaMessageSender.user : LunaMessageSender.ai,
          text: '历史消息 $i',
          sentAtMs: 1000 + i * 1000,
        ),
        growable: false,
      );
      await tester.pumpWidget(
        _app(
          const Scaffold(
            body: LunaChatFeed(
              conversationId: 'c_hydrate',
              messages: [],
              suppressNextEntranceAnimation: true,
            ),
          ),
        ),
      );
      await tester.pump();
      await tester.pumpWidget(
        _app(
          Scaffold(
            body: LunaChatFeed(
              conversationId: 'c_hydrate',
              messages: history,
              suppressNextEntranceAnimation: true,
            ),
          ),
        ),
      );
      await tester.pump();
      expect(find.byKey(LunaChatFeed.aiBubbleKey('h_5')), findsOneWidget);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
    });

    testWidgets('BUG-D04: Departing sub-page dispose() preserves parent floating toast', (tester) async {
      await tester.pumpWidget(
        _app(
          Scaffold(
            body: Builder(
              builder: (context) => ElevatedButton(
                key: const Key('push'),
                onPressed: () {
                  Navigator.of(context).push(
                    MaterialPageRoute<void>(
                      builder: (_) => const _PopDisposingPage(),
                    ),
                  );
                },
                child: const Text('push'),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('push')));
      await tester.pumpAndSettle();
      final parentContext = tester.element(find.byKey(const Key('push'), skipOffstage: false));
      Navigator.of(parentContext).pop();
      showLunaToast(
        parentContext,
        '已添加角色',
        anchor: LunaToastAnchor.floating,
      );
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));
      expect(find.text('已添加角色'), findsOneWidget);
      dismissLunaToast();
      await tester.pumpAndSettle();
    });

    testWidgets('BUG-D04 / F-03: Departing sub-page dispose() must NOT clear active parent header toast', (tester) async {
      await tester.pumpWidget(
        _app(
          Scaffold(
            body: Column(
              children: [
                const LunaGlassPageHeader(title: '设置'),
                Builder(
                  builder: (context) => ElevatedButton(
                    key: const Key('push_header'),
                    onPressed: () {
                      Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => const _PopDisposingPage(),
                        ),
                      );
                    },
                    child: const Text('push'),
                  ),
                ),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('push_header')));
      await tester.pumpAndSettle();
      final parentContext = tester.element(find.byKey(const Key('push_header'), skipOffstage: false));
      Navigator.of(parentContext).pop();
      showLunaToast(parentContext, '已保存');
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 50));
      await tester.pump(const Duration(milliseconds: 400));
      expect(
        find.text('已保存'),
        findsOneWidget,
        reason: 'F-03: departing route dispose() wiped fresh parent header toast',
      );
      dismissLunaToast();
      await tester.pumpAndSettle();
    });

    test('BUG-D14: Failed-group preservation & source/file guards for BUG-D16/D18/D21', () {
      // BUG-D16: Followup budget 60s normal / 90s sustain decoupled from API latency.
      final followup = File('lib/chat/luna_short_followup.dart').readAsStringSync();
      expect(followup.contains('_followupSustain ? 90 : 60'), isTrue);
      expect(followup.contains('_followupSustain ? 10 : 3'), isTrue);

      // BUG-D18: LunaEvent.current recorded strictly inside `if (manual)`.
      final updateIsland = File('lib/widgets/luna_update_island.dart').readAsStringSync();
      expect(
        RegExp(r'if\s*\(\s*manual\s*\)\s*\{\s*LunaDiagnostics\.record\(\s*LunaEvent\.current\s*\)')
            .hasMatch(updateIsland),
        isTrue,
      );

      // BUG-D21: Empty reply manual retry toast guard on foreground active conversation.
      final queue = File('lib/chat/luna_reply_queue.dart').readAsStringSync();
      expect(queue.contains('failure == LunaEvent.chatEmptyReply'), isTrue);
      expect(queue.contains('turn.followup == null'), isTrue);
      expect(queue.contains('模型没有返回正文，点警告图标重试'), isTrue);

      // BUG-D14: messagesForMemory keeps absolute positions across random failed/deferred rows.
      checkProperty<List<LunaChatMessage>>(
        'messagesForMemory excludes only replyDeferred/isCallRecord and preserves order',
        bugId: 'BUG-D14',
        trials: 200,
        maxSize: 30,
        generate: (rng, size) => List.generate(
          size,
          (i) => LunaChatMessage(
            id: 'm_$i',
            sender: i.isEven ? LunaMessageSender.user : LunaMessageSender.ai,
            text: 't_$i',
            callId: rng.nextBool(0.1) ? 'm_$i' : null,
            replyTurnId: rng.nextBool(0.1) ? 't_1' : null,
            replyDeferred: rng.nextBool(0.1),
            replyState: rng.nextBool(0.1) ? LunaReplyState.failed : null,
          ),
        ),
        property: (rows) {
          final mem = LunaChatStorage.messagesForMemory(rows);
          final expected = rows
              .where((m) => m.replyTurnId == null && !m.isCallRecord)
              .map((m) => m.id)
              .toList();
          expect(mem.map((m) => m.id).toList(), expected);
        },
      );
    });
  });
}
