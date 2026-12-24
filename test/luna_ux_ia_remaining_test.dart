import 'dart:ui' show Tristate;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/luna_chat_list_screen.dart';
import 'package:luna/screens/model_config_controls.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_prism_localizations.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/chat_feed/luna_scroll_to_bottom_pill.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';

Widget _wrapApp(
  Widget child, {
  String surfaceStyle = 'standard',
  String themeMode = 'light',
  Locale locale = const Locale('zh', 'CN'),
}) {
  final cfg = LunaRustBridge.appearanceConfig.value.copyWith(
    themeMode: themeMode,
    surfaceStyle: surfaceStyle,
    monetEnabled: false,
  );
  final resolved = LunaThemeResolver.resolve(
    cfg,
    platformBrightness: themeMode == 'dark'
        ? Brightness.dark
        : Brightness.light,
  );
  return LunaThemeScope(
    resolved: resolved,
    child: prism.Theme(
      data: resolved.prismTheme,
      child: MaterialApp(
        theme: resolved.materialTheme,
        locale: locale,
        supportedLocales: const [Locale('zh', 'CN'), Locale('en', 'US')],
        localizationsDelegates: lunaLocalizationsDelegates,
        home: Scaffold(
          body: LunaBackdropStyle(
            solidColor: resolved.homeBackgroundColor,
            adaptiveGlass: true,
            child: child,
          ),
        ),
      ),
    ),
  );
}

void main() {
  testWidgets(
    'SettingsScreen exposes top-level 模型与 API and renames 人设集 to 我的角色',
    (tester) async {
      await tester.pumpWidget(_wrapApp(const SettingsScreen()));
      await tester.pumpAndSettle();

      expect(find.byKey(SettingsScreen.modelEntryKey), findsOneWidget);
      expect(find.text('模型与 API'), findsOneWidget);
      expect(find.text('我的角色'), findsOneWidget);
      expect(find.text('人设集'), findsNothing);
    },
  );

  testWidgets(
    'LunaChatListScreen renders dismissible API setup banner when enabled',
    (tester) async {
      var configured = 0;
      var dismissed = 0;

      await tester.pumpWidget(
        _wrapApp(
          LunaChatListScreen(
            conversations: const [],
            conversationPreview: (_) => (message: null, lastAtMs: null),
            draftPreviewFor: (_) => null,
            onOpenRole: (_) {},
            onCreateRole: () {},
            onTogglePinRole: (_) {},
            onClearRoleChat: (_) async {},
            onDeleteRole: (_) async {},
            showApiSetupBanner: true,
            onOpenModelSetup: () => configured++,
            onDismissApiSetupBanner: () => dismissed++,
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byKey(LunaChatListScreen.apiSetupBannerKey), findsOneWidget);
      await tester.tap(find.byKey(LunaChatListScreen.apiSetupButtonKey));
      await tester.tap(find.byKey(LunaChatListScreen.apiSetupDismissKey));
      expect(configured, 1);
      expect(dismissed, 1);
    },
  );

  testWidgets('LunaModelPicker uses catalog icon instead of sparkleStar', (
    tester,
  ) async {
    final controller = AnimationController(
      vsync: const TestVSync(),
      value: 0.0,
    );
    addTearDown(controller.dispose);

    await tester.pumpWidget(
      _wrapApp(
        LunaModelPicker(
          rowKey: const Key('picker'),
          motion: controller,
          expanded: false,
          primaryModel: '',
          models: const <ModelCatalogEntry>[],
          accent: Colors.blue,
          onToggle: () {},
          onSelect: null,
          onDelete: null,
        ),
      ),
    );

    final icon = tester.widget<LunaSmoothGlyphIcon>(
      find.byType(LunaSmoothGlyphIcon).first,
    );
    expect(identical(icon.glyph, LunaGlyphs.catalog), isTrue);
    expect(identical(icon.glyph, LunaGlyphs.sparkleStar), isFalse);
  });

  testWidgets('LunaSheetDragHandle matches M3 32x4dp subtle styling', (
    tester,
  ) async {
    await tester.pumpWidget(_wrapApp(const LunaSheetDragHandle()));
    final container = tester.widget<Container>(find.byType(Container));
    expect(container.constraints?.minWidth, LunaSheetDragHandle.width);
    expect(container.constraints?.minHeight, LunaSheetDragHandle.height);
    final decoration = container.decoration as ShapeDecoration;
    expect(decoration.color!.a, lessThan(0.5));
  });

  testWidgets('LunaPrismSwitch renders soft-rimmed Apple-style switch in standard mode', (
    tester,
  ) async {
    bool current = false;
    await tester.pumpWidget(
      _wrapApp(
        StatefulBuilder(
          builder: (context, setState) => LunaPrismSwitch(
            value: current,
            semanticLabel: '测试开关',
            onChanged: (next) => setState(() => current = next),
          ),
        ),
        surfaceStyle: 'standard',
      ),
    );

    final semantics = tester.getSemantics(find.bySemanticsLabel('测试开关'));
    expect(semantics.flagsCollection.isToggled, Tristate.isFalse);

    final decorated = tester.widgetList<DecoratedBox>(
      find.byType(DecoratedBox),
    );
    final hasSoftRimTrack = decorated.any((box) {
      final shape = (box.decoration is ShapeDecoration)
          ? (box.decoration as ShapeDecoration).shape
          : null;
      return shape is OutlinedBorder && shape.side.width >= 1.0;
    });
    expect(hasSoftRimTrack, isTrue);

    await tester.tap(find.bySemanticsLabel('测试开关'));
    await tester.pumpAndSettle();
    expect(current, isTrue);
  });

  testWidgets(
    'showLunaGlassPopup uses localized Chinese close label under en_US locale',
    (tester) async {
      await tester.pumpWidget(
        _wrapApp(
          Builder(
            builder: (context) => TextButton(
              onPressed: () {
                showLunaGlassPopup<void>(
                  context,
                  builder: (_) => const Text('popup'),
                );
              },
              child: const Text('open'),
            ),
          ),
          locale: const Locale('en', 'US'),
        ),
      );

      await tester.tap(find.text('open'));
      await tester.pumpAndSettle();

      final barrier = tester.widget<ModalBarrier>(
        find.byType(ModalBarrier).last,
      );
      expect(barrier.semanticsLabel, '关闭');
      expect(barrier.semanticsLabel, isNot('Dismiss'));
    },
  );

  testWidgets(
    'LunaChatFeed tracks awayFromBottom and jumps back via LunaFeedScrollController',
    (tester) async {
      final controller = LunaFeedScrollController();
      addTearDown(controller.dispose);
      final messages = List<LunaChatMessage>.generate(
        40,
        (i) => LunaChatMessage(
          id: 'm$i',
          text: '这是第 $i 条足够长的消息用来撑满屏幕高度并触发滚动条',
          sender: i.isEven ? LunaMessageSender.user : LunaMessageSender.ai,
          sentAtMs: 1700000000000 + i * 60000,
        ),
      );

      await tester.pumpWidget(
        _wrapApp(
          Stack(
            children: [
              LunaChatFeed(
                conversationId: 'c1',
                messages: messages,
                feedScrollController: controller,
              ),
              ValueListenableBuilder(
                valueListenable: controller,
                builder: (_, state, _) => LunaScrollToBottomPill(
                  pillKey: const Key('pill'),
                  visible: state.away,
                  label: state.unseen > 0 ? '${state.unseen} 条新消息' : '回到底部',
                  emphasized: state.unseen > 0,
                  onTap: controller.jumpToLatest,
                ),
              ),
            ],
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.drag(
        find.byKey(LunaChatFeed.feedListKey),
        const Offset(0, 1200),
      );
      await tester.pumpAndSettle();
      expect(controller.value.away, isTrue);
      expect(find.text('回到底部'), findsOneWidget);

      await tester.tap(find.byKey(const Key('pill')));
      await tester.pumpAndSettle();
      expect(controller.value.away, isFalse);
      expect(controller.value.unseen, 0);
    },
  );
}
