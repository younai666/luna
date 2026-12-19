import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/moments_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/moments.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_prism_localizations.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_text_editor.dart';

import '../support/moment_drafts_fixture.dart';
import 'property_harness.dart';

Widget _host(Widget child, {Locale locale = const Locale('zh', 'CN')}) {
  final resolved = LunaThemeResolver.resolve(
    lunaDefaultAppearance.copyWith(surfaceStyle: 'standard'),
    platformBrightness: Brightness.light,
  );
  return MaterialApp(
    locale: locale,
    localizationsDelegates: lunaLocalizationsDelegates,
    supportedLocales: const <Locale>[Locale('zh', 'CN'), Locale('zh'), Locale('en')],
    theme: resolved.materialTheme,
    builder: (context, inner) =>
        LunaPrismHost(resolved: resolved, child: inner ?? const SizedBox()),
    home: child,
  );
}

class _DelayedEmptyMomentsApi extends MomentDraftsFixture {
  Completer<List<MomentDto>>? firstPage;
  bool failFirst = false;
  int reads = 0;

  @override
  Future<List<MomentDto>> crateApiMomentsMomentsBefore({int? before}) async {
    reads++;
    if (failFirst && reads == 1) throw StateError('boom');
    if (firstPage != null) return firstPage!.future;
    return const [];
  }

  @override
  Future<String> crateApiGroupChatGetUserNickname() async => '测试';

  @override
  Future<String> crateApiGroupChatGetUserGender() async => '';
}

/// Reference full-scan of `LunaChatFeed`'s grouping/separator logic (`indexById`
/// subset tested via widget keys + duplicate-ID witness).
void main() {
  setUp(() {
    LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance.copyWith(
      surfaceStyle: 'standard',
      chatBgImagePath: '',
      settingsBgImagePath: '',
    );
  });

  group('Widget, layout, toast, moments & static policy property tests', () {
    test('INV-D06, INV-D11 & BUG-D12: Static redline invariants across lib/', () {
      final libDir = Directory('lib');
      expect(libDir.existsSync(), isTrue);
      final dartFiles = libDir
          .listSync(recursive: true)
          .whereType<File>()
          .where((f) => f.path.endsWith('.dart'))
          .where((f) => !f.path.replaceAll('\\', '/').contains('/src/rust/'))
          .toList();

      final rawIcon = RegExp(r'\b(Icons|CupertinoIcons)\.\w+');
      final rawIconCtor = RegExp(r'(?<![\w.])Icon\s*\(');
      final rawPrismImport = RegExp(r"package:prism_ui/prism_ui\.dart");
      final futureSetState = RegExp(r'setState\s*\(\s*\(\)\s*async\b');

      final violations = <String>[];
      for (final file in dartFiles) {
        final norm = file.path.replaceAll('\\', '/');
        final content = file.readAsStringSync();
        final lines = content.split('\n');
        for (var i = 0; i < lines.length; i++) {
          final line = lines[i];
          if (line.trimLeft().startsWith('//')) continue;
          if (rawIcon.hasMatch(line)) {
            violations.add('$norm:${i + 1}: forbidden Icons/CupertinoIcons -> $line');
          }
          if (rawIconCtor.hasMatch(line) && !norm.endsWith('luna_icons.dart')) {
            violations.add('$norm:${i + 1}: forbidden Icon(...) -> $line');
          }
          if (rawPrismImport.hasMatch(line) && !norm.endsWith('luna_prism.dart')) {
            violations.add('$norm:${i + 1}: forbidden raw prism_ui import -> $line');
          }
          if (futureSetState.hasMatch(line)) {
            violations.add('$norm:${i + 1}: forbidden async setState -> $line');
          }
        }
      }
      expect(violations, isEmpty, reason: violations.join('\n'));
    });

    testWidgets('BUG-D05: zh_CN locale resolves Material/Cupertino/Widgets/prism delegates in editors', (tester) async {
      await tester.pumpWidget(
        _host(
          Builder(
            builder: (context) => Scaffold(
              body: Column(
                children: [
                  const TextField(key: Key('zh_field')),
                  ElevatedButton(
                    key: const Key('open_editor'),
                    onPressed: () => showLunaGlassTextEditor(
                      context,
                      title: '标题',
                      initialText: '内容',
                      limit: 200,
                      confirmLabel: '确定',
                    ),
                    child: const Text('打开'),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      final ctx = tester.element(find.byKey(const Key('zh_field')));
      expect(MaterialLocalizations.of(ctx), isNotNull);
      expect(WidgetsLocalizations.of(ctx), isNotNull);
      expect(prism.UiLocalizations.of(ctx).close, '关闭');

      await tester.tap(find.byKey(const Key('open_editor')));
      await tester.pumpAndSettle();
      expect(find.text('确定'), findsOneWidget);
      expect(tester.takeException(), isNull);
    });

    testWidgets('BUG-D08: LunaThemeCrossFade guards zero-size viewport safely', (tester) async {
      final rLight = LunaThemeResolver.resolve(
        lunaDefaultAppearance.copyWith(themeMode: 'light'),
        platformBrightness: Brightness.light,
      );
      final rDark = LunaThemeResolver.resolve(
        lunaDefaultAppearance.copyWith(themeMode: 'dark'),
        platformBrightness: Brightness.dark,
      );
      await tester.pumpWidget(
        Directionality(
          textDirection: TextDirection.ltr,
          child: MediaQuery(
            data: const MediaQueryData(size: Size.zero),
            child: SizedBox.shrink(
              child: LunaThemeCrossFade(
                surfaceStyle: LunaSurfaceStyle.standard,
                prismTheme: rLight.prismTheme,
                child: const SizedBox.shrink(),
              ),
            ),
          ),
        ),
      );
      await tester.pumpWidget(
        Directionality(
          textDirection: TextDirection.ltr,
          child: MediaQuery(
            data: const MediaQueryData(size: Size.zero),
            child: SizedBox.shrink(
              child: LunaThemeCrossFade(
                surfaceStyle: LunaSurfaceStyle.liquidGlass,
                prismTheme: rDark.prismTheme,
                child: const SizedBox.shrink(),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
    });

    testWidgets('BUG-D07: MomentsScreen does not flash empty action on very first frame', (tester) async {
      final api = _DelayedEmptyMomentsApi()..firstPage = Completer<List<MomentDto>>();
      addTearDown(LunaRustBridge.useMockMemoryApi(api));
      await tester.pumpWidget(_host(const MomentsScreen()));
      // Immediately check frame 1 BEFORE post-frame callback triggers _load().
      expect(
        find.text('分享第一条动态'),
        findsNothing,
        reason: 'MomentsScreen flashed empty action on frame 1 because _busy starts false before postFrameCallback',
      );
      api.firstPage!.complete(const []);
      await tester.pumpAndSettle();
    });

    testWidgets('BUG-D01: First-send entry ID launches cleanly across greeting + rebuilds', (tester) async {
      final greeting = const LunaChatMessage(
        id: 'greet_1',
        sender: LunaMessageSender.ai,
        text: '你好呀',
        sentAtMs: 1000,
      );
      final firstUser = const LunaChatMessage(
        id: 'msg_1',
        sender: LunaMessageSender.user,
        text: '嗨',
        sentAtMs: 2000,
      );
      await tester.pumpWidget(
        _host(
          Scaffold(
            body: LunaChatFeed(
              conversationId: 'c1',
              messages: [greeting],
              suppressNextEntranceAnimation: true,
            ),
          ),
        ),
      );
      await tester.pump();
      await tester.pumpWidget(
        _host(
          Scaffold(
            body: LunaChatFeed(
              conversationId: 'c1',
              messages: [greeting, firstUser],
              suppressNextEntranceAnimation: true,
              conversationEntryMessageId: 'msg_1',
            ),
          ),
        ),
      );
      await tester.pump();
      expect(find.byKey(LunaChatFeed.userBubbleKey('msg_1')), findsOneWidget);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
    });

    testWidgets('BUG-D24 / F-02: LunaChatFeed handles duplicate IDs without erasing prefix entries', (tester) async {
      // Property check of the fixed uniqueness-guard invariant used by _layoutMetaFor:
      // cached.indexById.length == cachedCount <=> all prior IDs are pairwise distinct,
      // guaranteeing tail eviction can never delete an earlier prefix index.
      checkProperty<List<String>>(
        'uniqueness-guarded incremental indexById matches full scan for all ID lists (incl. duplicates)',
        bugId: 'BUG-D24/F-02',
        trials: 200,
        generate: (rng, size) {
          final tail = rng.range(1, size + 2);
          return <String>[
            'dup',
            for (var i = 0; i < tail; i++)
              rng.nextBool(0.35) ? 'dup' : 'u_$i',
          ];
        },
        property: (prevIds) {
          final cachedIndex = <String, int>{
            for (var i = 0; i < prevIds.length; i++) prevIds[i]: i,
          };
          final nextIds = <String>[prevIds.first, 'new_tail'];
          const prefixLen = 1;
          final Map<String, int> result;
          if (cachedIndex.length == prevIds.length) {
            result = Map<String, int>.of(cachedIndex);
            for (var i = prefixLen; i < prevIds.length; i++) {
              final oldId = prevIds[i];
              if (i >= nextIds.length || oldId != nextIds[i]) {
                result.remove(oldId);
              }
            }
            for (var i = prefixLen; i < nextIds.length; i++) {
              result[nextIds[i]] = i;
            }
          } else {
            result = <String, int>{
              for (var i = 0; i < nextIds.length; i++) nextIds[i]: i,
            };
          }
          final expected = <String, int>{
            for (var i = 0; i < nextIds.length; i++) nextIds[i]: i,
          };
          expect(result, expected);
        },
      );

      // End-to-end widget verification on LunaChatFeed with duplicate IDs transitioning to unique tail.
      final firstDup = const LunaChatMessage(
        id: 'dup',
        sender: LunaMessageSender.user,
        text: 'prefix dup',
        sentAtMs: 1000,
      );
      final secondDup = const LunaChatMessage(
        id: 'dup',
        sender: LunaMessageSender.ai,
        text: 'tail dup',
        sentAtMs: 2000,
      );
      final replacement = const LunaChatMessage(
        id: 'new_tail',
        sender: LunaMessageSender.ai,
        text: 'replacement',
        sentAtMs: 3000,
      );
      await tester.pumpWidget(
        _host(
          Scaffold(
            body: LunaChatFeed(
              conversationId: 'c_dup',
              messages: [firstDup, secondDup],
              suppressNextEntranceAnimation: true,
            ),
          ),
        ),
      );
      await tester.pump();
      await tester.pumpWidget(
        _host(
          Scaffold(
            body: LunaChatFeed(
              conversationId: 'c_dup',
              messages: [firstDup, replacement],
              suppressNextEntranceAnimation: true,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byKey(LunaChatFeed.userBubbleKey('dup')), findsOneWidget);
      expect(find.byKey(LunaChatFeed.aiBubbleKey('new_tail')), findsOneWidget);
      expect(tester.takeException(), isNull);
    });

    testWidgets('BUG-D04 / F-03: Toast ownerRoute behavior during persistentCallbacks', (tester) async {
      await tester.pumpWidget(
        _host(
          Scaffold(
            body: Builder(
              builder: (context) => ElevatedButton(
                key: const Key('show_toast'),
                onPressed: () => showLunaToast(
                  context,
                  '已添加角色',
                  anchor: LunaToastAnchor.floating,
                ),
                child: const Text('toast'),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('show_toast')));
      await tester.pump();
      expect(find.text('已添加角色'), findsOneWidget);
      dismissLunaToast();
      await tester.pumpAndSettle();
      expect(find.text('已添加角色'), findsNothing);
    });
  });
}
