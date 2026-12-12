import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/main.dart';
import 'package:luna/luna_home_page.dart';
import 'package:luna/screens/startup_agreement.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';

const _vault = MethodChannel('com.luna.luna/vault');
final _title = find.text('先说好再进门');
final _home = find.byType(LunaHomePage, skipOffstage: false);
final _exit = find.text('不同意并退出');
Finder _agree([int seconds = 0]) =>
    find.text(seconds == 0 ? '同意并进入' : '同意并进入 (${seconds}s)');

prism.PressSurface _button(WidgetTester tester, Finder label) => tester.widget(
  find.ancestor(of: label, matching: find.byType(prism.PressSurface)),
);

class _AgreementStore {
  int version = 0;
  final writes = <int>[];
  Future<int>? pendingRead;
  Future<bool>? pendingWrite;

  Future<Object?> handle(MethodCall call) async {
    switch (call.method) {
      case 'loadAgreementVersion':
        return pendingRead ?? version;
      case 'saveAgreementVersion':
        final next = call.arguments as int;
        writes.add(next);
        if (await (pendingWrite ?? Future.value(true))) {
          version = next;
          return true;
        }
        return false;
      default:
        throw MissingPluginException();
    }
  }
}

void main() {
  final messenger =
      TestWidgetsFlutterBinding.ensureInitialized().defaultBinaryMessenger;
  late _AgreementStore store;
  late List<MethodCall> platformCalls;

  setUp(() {
    store = _AgreementStore();
    platformCalls = [];
    messenger.setMockMethodCallHandler(_vault, store.handle);
    messenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      platformCalls.add(call);
      return null;
    });
  });

  tearDown(() {
    messenger.setMockMethodCallHandler(_vault, null);
    messenger.setMockMethodCallHandler(SystemChannels.platform, null);
  });

  testWidgets('first launch mounts no chat and blocks backdrop taps and Back', (
    tester,
  ) async {
    final loaded = Completer<int>();
    store.pendingRead = loaded.future;
    var entries = 0;
    await tester.pumpWidget(LunaApp(onEnter: () => entries++));
    expect(_home, findsNothing);
    expect(_title, findsNothing);
    await tester.binding.handlePopRoute();

    loaded.complete(0);
    await tester.pumpAndSettle();
    expect(_title, findsOneWidget);
    expect(find.textContaining('内容与合规自负：', findRichText: true), findsOneWidget);
    expect(_home, findsNothing);
    expect(_button(tester, _agree(3)).onPressed, isNull);
    await tester.tapAt(const Offset(8, 100));
    await tester.binding.handlePopRoute();
    await tester.pump();
    expect(_title, findsOneWidget);
    expect(_home, findsNothing);
    expect(entries, 0);
    expect(store.writes, isEmpty);
    expect(
      platformCalls.where((call) => call.method == 'SystemNavigator.pop'),
      isEmpty,
    );
  });

  testWidgets(
    'accept unlocks after three seconds and only enters after saving',
    (tester) async {
      final committing = Completer<bool>();
      store.pendingWrite = committing.future;
      var entries = 0;
      await tester.pumpWidget(LunaApp(onEnter: () => entries++));
      await tester.pump();
      expect(_button(tester, _agree(3)).onPressed, isNull);
      await tester.pump(const Duration(seconds: 1));
      expect(_button(tester, _agree(2)).onPressed, isNull);
      await tester.pump(const Duration(milliseconds: 1999));
      final locked = _agree(1);
      expect(_button(tester, locked).onPressed, isNull);
      await tester.tap(locked);
      expect(store.writes, isEmpty);
      expect(_home, findsNothing);

      await tester.pump(const Duration(milliseconds: 1));
      expect(_button(tester, _agree()).onPressed, isNotNull);
      await tester.tap(_agree());
      await tester.pump();
      expect(store.writes, [LunaStartupAgreement.version]);
      expect(store.version, 0);
      expect(_home, findsNothing);
      expect(_button(tester, _agree()).onPressed, isNull);
      expect(entries, 0);

      committing.complete(true);
      await tester.pumpAndSettle();
      expect(_title, findsNothing);
      expect(_home, findsOneWidget);
      expect(store.version, LunaStartupAgreement.version);
      expect(entries, 1);

      await tester.pumpWidget(const SizedBox.shrink());
      await tester.pumpWidget(LunaApp(onEnter: () => entries++));
      await tester.pumpAndSettle();
      expect(_title, findsNothing);
      expect(_home, findsOneWidget);
      expect(entries, 2);
      expect(store.writes, [LunaStartupAgreement.version]);
    },
  );

  testWidgets('a different recorded version requires agreement again', (
    tester,
  ) async {
    store.version = LunaStartupAgreement.version + 1;
    await tester.pumpWidget(const LunaApp());
    await tester.pumpAndSettle();
    expect(_title, findsOneWidget);
    expect(_home, findsNothing);
    expect(_button(tester, _agree(3)).onPressed, isNull);
    expect(store.writes, isEmpty);
  });

  testWidgets('foreground return invokes the callback after accepting', (
    tester,
  ) async {
    var resumes = 0;
    final app = LunaApp(onResume: () => resumes++);

    Future<void> lifecycle(AppLifecycleState state) async {
      tester.binding.handleAppLifecycleStateChanged(state);
      await tester.pump();
    }

    await tester.pumpWidget(app);
    await lifecycle(AppLifecycleState.paused);
    await lifecycle(AppLifecycleState.resumed);
    expect(resumes, 0);

    store.version = LunaStartupAgreement.version;
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pumpWidget(app);
    await tester.pumpAndSettle();
    expect(_home, findsOneWidget);
    await lifecycle(AppLifecycleState.paused);
    expect(resumes, 0);
    await lifecycle(AppLifecycleState.resumed);
    expect(resumes, 1);
  });

  testWidgets('declining exits immediately and leaves the agreement due', (
    tester,
  ) async {
    await tester.pumpWidget(const LunaApp());
    await tester.pumpAndSettle();
    expect(_button(tester, _agree(3)).onPressed, isNull);
    await tester.tap(_exit);
    await tester.pump();
    expect(
      platformCalls.where((call) => call.method == 'SystemNavigator.pop'),
      hasLength(1),
    );
    expect(_home, findsNothing);
    expect(store.writes, isEmpty);

    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pumpWidget(const LunaApp());
    await tester.pumpAndSettle();
    expect(_title, findsOneWidget);
    expect(_home, findsNothing);
  });

  testWidgets('write failure keeps the gate closed and permits a retry', (
    tester,
  ) async {
    store.pendingWrite = Future.value(false);
    await tester.pumpWidget(const LunaApp());
    await tester.pump();
    await tester.pump(const Duration(seconds: 3));
    await tester.pumpAndSettle();
    await tester.tap(_agree());
    await tester.pump();
    expect(find.text('暂时无法保存同意记录，请重试。'), findsOneWidget);
    expect(_home, findsNothing);
    expect(store.version, 0);

    store.pendingWrite = null;
    await tester.tap(_agree());
    await tester.pumpAndSettle();
    expect(store.version, LunaStartupAgreement.version);
    expect(_home, findsOneWidget);
  });

  testWidgets(
    'light glass keeps actions visible on a compact large-text screen',
    (tester) async {
      final appearance = LunaRustBridge.appearanceConfig;
      final previous = appearance.value;
      appearance.value = lunaDefaultAppearance.copyWith(
        presetId: 'custom_colors',
        accentColor: 0xFF5BB8FF,
        chatBgColor: LunaColors.warmIvoryArgb,
        chatBgImagePath: '',
        settingsBgColor: LunaColors.defaultBackgroundArgb,
        settingsBgImagePath: '',
        customColorMask:
            LunaCustomColorBit.accent |
            LunaCustomColorBit.chatBg |
            LunaCustomColorBit.homeBg,
      );
      tester.view.devicePixelRatio = 1;
      tester.view.physicalSize = const Size(320, 470);
      tester.platformDispatcher.textScaleFactorTestValue = 1.6;
      addTearDown(() {
        appearance.value = previous;
        tester.view.resetDevicePixelRatio();
        tester.view.resetPhysicalSize();
        tester.platformDispatcher.clearTextScaleFactorTestValue();
      });
      await tester.pumpWidget(const LunaApp());
      await tester.pumpAndSettle();
      expect(
        LunaBackdropStyle.glassToneOf(tester.element(_title)),
        LunaGlassTone.light,
      );
      expect(_exit.hitTestable(), findsOneWidget);
      expect(_agree(3).hitTestable(), findsOneWidget);
      expect(tester.takeException(), isNull);
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );
}
