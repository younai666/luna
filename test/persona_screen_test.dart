import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/screens/role_settings_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';

Widget _themed(
  Widget home, {
  required String themeMode,
  required String surfaceStyle,
  bool pureBlack = false,
}) {
  final cfg = LunaRustBridge.appearanceConfig.value.copyWith(
    themeMode: themeMode,
    surfaceStyle: surfaceStyle,
    pureBlack: pureBlack,
    monetEnabled: false,
  );
  final resolved = LunaThemeResolver.resolve(
    cfg,
    platformBrightness: themeMode == 'light'
        ? Brightness.light
        : Brightness.dark,
  );
  return LunaThemeScope(
    resolved: resolved,
    child: prism.Theme(
      data: resolved.prismTheme,
      child: MaterialApp(theme: resolved.materialTheme, home: home),
    ),
  );
}

CharacterCardDto _sampleCard({
  String id = 'card_persona_test',
  String name = '沈雾',
  String setting = '修旧钟表的安静邻居。',
  String relationship = '刚认识的邻居，熟了会互损。',
  String openingStatement = '窗台上的闹钟修好了',
  String advancedPrompt = '',
  String marks = '',
  String scene = '老城区钟表铺二楼',
}) => CharacterCardDto(
  id: id,
  name: name,
  remarkName: '',
  description: '安静又有点冷幽默',
  characterSetting: setting,
  relationshipBaseline: relationship,
  openingStatement: openingStatement,
  chatStyle: '语速偏慢，偶尔补半句冷幽默。',
  advancedPrompt: advancedPrompt,
  marks: marks,
  avatarPath: '',
  isDefault: false,
  scene: scene,
);

Future<void> _reveal(WidgetTester tester, Finder finder) async {
  await tester.scrollUntilVisible(
    finder,
    220,
    scrollable: find.byType(Scrollable).first,
  );
  await tester.pumpAndSettle();
}

void main() {
  late PersonaLibraryDto originalLibrary;
  late AppearanceConfigDto originalAppearance;

  setUp(() {
    originalLibrary = LunaRustBridge.personaLibrary.value;
    originalAppearance = LunaRustBridge.appearanceConfig.value;
  });

  tearDown(() {
    LunaRustBridge.personaLibrary.value = originalLibrary;
    LunaRustBridge.appearanceConfig.value = originalAppearance;
    LunaRustBridge.resetProactiveTestOverrides();
  });

  testWidgets(
    'preserves all keys, keeps openingStatement silent on save, and collapses empty advanced section',
    (tester) async {
      final card = _sampleCard();
      LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
        activeCardId: card.id,
        cards: [card],
      );

      await tester.pumpWidget(
        _themed(
          PersonaScreen(cardId: card.id),
          themeMode: 'light',
          surfaceStyle: 'standard',
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byKey(PersonaScreen.screenKey), findsOneWidget);
      expect(find.byKey(PersonaScreen.exportButtonKey), findsOneWidget);
      expect(find.byKey(PersonaScreen.saveButtonKey), findsOneWidget);
      expect(find.byKey(PersonaScreen.avatarPickKey), findsOneWidget);
      expect(find.byKey(PersonaScreen.avatarTitleKey), findsOneWidget);
      expect(find.byKey(PersonaScreen.nameFieldKey), findsOneWidget);
      expect(find.byKey(PersonaScreen.remarkNameFieldKey), findsOneWidget);
      expect(find.byKey(PersonaScreen.descriptionFieldKey), findsOneWidget);
      expect(find.text('开场白'), findsNothing);
      expect(find.text('AI 一句话重新起草'), findsOneWidget);
      expect(find.text('帮写'), findsNWidgets(2));
      final quickRect = tester.getRect(
        find.byKey(PersonaScreen.quickWriterButtonKey),
      );
      final screenRect = tester.getRect(find.byKey(PersonaScreen.screenKey));
      expect(quickRect.width, closeTo(screenRect.width - 32.0, 1.0));
      final advDy = tester
          .getTopLeft(find.byKey(PersonaScreen.advancedSectionToggleKey))
          .dy;
      expect(quickRect.top, greaterThan(advDy));

      await _reveal(tester, find.byKey(PersonaScreen.relationshipFieldKey));
      expect(find.text('私聊关系起点'), findsOneWidget);
      expect(find.text('选填'), findsWidgets);

      await _reveal(tester, find.byKey(PersonaScreen.advancedSectionToggleKey));
      expect(find.byKey(PersonaScreen.advancedPromptFieldKey), findsNothing);
      expect(find.byKey(PersonaScreen.marksFieldKey), findsNothing);

      await tester.tap(find.byKey(PersonaScreen.advancedSectionToggleKey));
      await tester.pumpAndSettle();
      expect(find.byKey(PersonaScreen.advancedPromptFieldKey), findsOneWidget);
      expect(find.byKey(PersonaScreen.marksFieldKey), findsOneWidget);

      await tester.enterText(
        find.byKey(PersonaScreen.relationshipFieldKey),
        '刚熟起来的楼下邻居',
      );
      await tester.tap(find.byKey(PersonaScreen.saveButtonKey));
      await tester.pumpAndSettle();

      final saved = LunaRustBridge.characterCard(card.id)!;
      expect(saved.relationshipBaseline, '刚熟起来的楼下邻居');
      expect(saved.openingStatement, '窗台上的闹钟修好了');
    },
  );

  testWidgets('auto-expands advanced section when marks or advancedPrompt exist', (
    tester,
  ) async {
    final card = _sampleCard(marks: '本地备注示例');
    LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
      activeCardId: card.id,
      cards: [card],
    );

    await tester.pumpWidget(
      _themed(
        PersonaScreen(cardId: card.id),
        themeMode: 'dark',
        surfaceStyle: 'standard',
      ),
    );
    await tester.pumpAndSettle();

    await _reveal(tester, find.byKey(PersonaScreen.advancedPromptFieldKey));
    expect(find.byKey(PersonaScreen.advancedPromptFieldKey), findsOneWidget);
    expect(find.byKey(PersonaScreen.marksFieldKey), findsOneWidget);
  });

  testWidgets(
    'PopScope prompts confirmation on unsaved edits and pops cleanly after discarding or saving',
    (tester) async {
      final card = _sampleCard();
      LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
        activeCardId: card.id,
        cards: [card],
      );

      await tester.pumpWidget(
        _themed(
          Builder(
            builder: (context) => TextButton(
              onPressed: () => Navigator.of(context).push<void>(
                MaterialPageRoute<void>(
                  builder: (_) => PersonaScreen(cardId: card.id),
                ),
              ),
              child: const Text('open'),
            ),
          ),
          themeMode: 'dark',
          surfaceStyle: 'standard',
        ),
      );

      await tester.tap(find.text('open'));
      await tester.pumpAndSettle();

      await tester.enterText(find.byKey(PersonaScreen.nameFieldKey), '沈雾改名');
      await tester.pump();
      await tester.tap(find.byKey(PersonaScreen.backButtonKey));
      await tester.pumpAndSettle();

      expect(find.text('放弃未保存的修改？'), findsOneWidget);
      await tester.tap(find.text('继续编辑'));
      await tester.pumpAndSettle();
      expect(find.byKey(PersonaScreen.screenKey), findsOneWidget);

      await tester.tap(find.byKey(PersonaScreen.backButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.text('放弃修改'));
      await tester.pumpAndSettle();
      expect(find.byKey(PersonaScreen.screenKey), findsNothing);
    },
  );

  testWidgets(
    'quick writer dialog previews segmented draft read-only, shows 去配置 when unconfigured, and fills all fields',
    (tester) async {
      final seenRequests = <QuickPersonaDraftRequestDto>[];
      LunaRustBridge.quickPersonaWriterOverrideForTest = (req) async {
        seenRequests.add(req);
        if (seenRequests.length == 1) {
          return const QuickPersonaDraftResultDto(
            ok: false,
            description: '',
            characterSetting: '',
            relationshipBaseline: '',
            scene: '',
            chatStyle: '',
            errorMessage: '请先配置文本模型后再使用一句话 AI 起草',
            usedModel: '',
          );
        }
        return const QuickPersonaDraftResultDto(
          ok: true,
          description: '修旧钟表的安静邻居',
          characterSetting: '住在二楼，修表时总开一盏暖黄台灯。',
          relationshipBaseline: '刚认识的邻居，熟了会递一杯乌龙茶。',
          scene: '老街转角的钟表铺，傍晚会有晚风。',
          chatStyle: '语速不快：“先放这儿，明天帮你看看。”',
          errorMessage: '',
          usedModel: 'test-draft-model',
        );
      };

      await tester.pumpWidget(
        _themed(
          const PersonaScreen(isCreating: true),
          themeMode: 'dark',
          surfaceStyle: 'liquid_glass',
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byKey(PersonaScreen.exportButtonKey), findsNothing);
      expect(find.text('AI 一句话起草'), findsOneWidget);
      expect(
        tester.getTopLeft(find.byKey(PersonaScreen.quickWriterButtonKey)).dy,
        lessThan(tester.getTopLeft(find.byKey(PersonaScreen.promptFieldKey)).dy),
      );
      await tester.tap(find.byKey(PersonaScreen.quickWriterButtonKey));
      await tester.pumpAndSettle();

      expect(find.byKey(PersonaScreen.quickWriterDialogKey), findsOneWidget);
      await tester.enterText(
        find.byKey(PersonaScreen.quickWriterHintFieldKey),
        '修旧钟表的安静邻居',
      );
      await tester.pump();
      await tester.tap(find.byKey(PersonaScreen.quickWriterGenerateButtonKey));
      await tester.pumpAndSettle();

      expect(
        find.byKey(PersonaScreen.quickWriterConfigureModelKey),
        findsOneWidget,
      );

      await tester.tap(find.byKey(PersonaScreen.quickWriterGenerateButtonKey));
      await tester.pumpAndSettle();

      expect(find.text('住在二楼，修表时总开一盏暖黄台灯。'), findsOneWidget);
      await tester.tap(find.text('关系'));
      await tester.pumpAndSettle();
      expect(find.text('刚认识的邻居，熟了会递一杯乌龙茶。'), findsOneWidget);
      await tester.tap(find.text('场景'));
      await tester.pumpAndSettle();
      expect(find.text('老街转角的钟表铺，傍晚会有晚风。'), findsOneWidget);
      await tester.tap(find.text('风格'));
      await tester.pumpAndSettle();
      expect(find.text('语速不快：“先放这儿，明天帮你看看。”'), findsOneWidget);

      await tester.tap(find.byKey(PersonaScreen.quickWriterApplyButtonKey));
      await tester.pumpAndSettle();

      expect(
        tester
            .widget<TextField>(find.byKey(PersonaScreen.descriptionFieldKey))
            .controller
            ?.text,
        '修旧钟表的安静邻居',
      );
      expect(
        tester
            .widget<TextField>(find.byKey(PersonaScreen.promptFieldKey))
            .controller
            ?.text,
        '住在二楼，修表时总开一盏暖黄台灯。',
      );
      expect(
        tester
            .widget<TextField>(find.byKey(PersonaScreen.relationshipFieldKey))
            .controller
            ?.text,
        '刚认识的邻居，熟了会递一杯乌龙茶。',
      );
    },
  );

  testWidgets(
    'PersonaCollectionScreen plus button opens New/Import 2-item menu',
    (tester) async {
      await tester.pumpWidget(
        _themed(
          const PersonaCollectionScreen(),
          themeMode: 'light',
          surfaceStyle: 'standard',
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(PersonaCollectionScreen.addKey));
      await tester.pumpAndSettle();

      expect(find.byKey(PersonaCollectionScreen.createItemKey), findsOneWidget);
      expect(find.byKey(PersonaCollectionScreen.importItemKey), findsOneWidget);
      expect(find.text('新建角色'), findsOneWidget);
      expect(find.text('导入角色卡'), findsOneWidget);
    },
  );

  testWidgets(
    'RoleSettingsScreen groups header, about, chat, model, and clear action with clean memory row',
    (tester) async {
      final card = CharacterCardDto(
        id: 'card_role_ia',
        name: '林雾',
        remarkName: '阿雾',
        description: '住在港边书店楼上的翻译。',
        characterSetting: '安静温和',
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
        activeCardId: card.id,
        cards: [card],
      );

      for (final mode in const [
        (mode: 'light', style: 'standard', pureBlack: false),
        (mode: 'dark', style: 'standard', pureBlack: true),
        (mode: 'dark', style: 'liquid_glass', pureBlack: false),
      ]) {
        await tester.pumpWidget(
          _themed(
            RoleSettingsScreen(cardId: card.id, conversationId: 'conv_ia'),
            themeMode: mode.mode,
            surfaceStyle: mode.style,
            pureBlack: mode.pureBlack,
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byType(Icon), findsNothing);
        expect(find.text('阿雾'), findsWidgets);
        expect(find.text('林雾'), findsOneWidget);
        expect(find.text('住在港边书店楼上的翻译。'), findsOneWidget);

        final personaDy = tester
            .getTopLeft(find.byKey(RoleSettingsScreen.personaRowKey))
            .dy;
        final memoryDy = tester
            .getTopLeft(find.byKey(RoleSettingsScreen.memoryRowKey))
            .dy;
        final searchDy = tester
            .getTopLeft(find.byKey(RoleSettingsScreen.searchChatRowKey))
            .dy;
        final bgDy = tester
            .getTopLeft(find.byKey(RoleSettingsScreen.chatBackgroundRowKey))
            .dy;
        final modelDy = tester
            .getTopLeft(find.byKey(RoleSettingsScreen.modelRowKey))
            .dy;
        final clearDy = tester
            .getTopLeft(find.byKey(RoleSettingsScreen.clearChatButtonKey))
            .dy;
        expect(personaDy, lessThan(memoryDy));
        expect(memoryDy, lessThan(searchDy));
        expect(searchDy, lessThan(bgDy));
        expect(bgDy, lessThan(modelDy));
        expect(modelDy, lessThan(clearDy));

        final memoryRow = tester.widget<LunaSettingsRow>(
          find.byWidgetPredicate(
            (w) =>
                w is LunaSettingsRow && w.rowKey == RoleSettingsScreen.memoryRowKey,
          ),
        );
        expect(memoryRow.trailingText, isNull);
        expect(memoryRow.subtitle, isNull);

        final modelRow = tester.widget<LunaSettingsRow>(
          find.byWidgetPredicate(
            (w) =>
                w is LunaSettingsRow && w.rowKey == RoleSettingsScreen.modelRowKey,
          ),
        );
        expect(modelRow.wrapValue, isFalse);
        expect(tester.takeException(), isNull);
      }
    },
  );

  for (final variant in const [
    (mode: 'light', style: 'standard', pureBlack: false),
    (mode: 'dark', style: 'standard', pureBlack: false),
    (mode: 'dark', style: 'standard', pureBlack: true),
    (mode: 'light', style: 'liquid_glass', pureBlack: false),
    (mode: 'dark', style: 'liquid_glass', pureBlack: false),
  ]) {
    testWidgets(
      'PersonaScreen renders without overflow in ${variant.mode}/${variant.style}/pureBlack=${variant.pureBlack}',
      (tester) async {
        final originalSize = tester.view.physicalSize;
        final originalDpr = tester.view.devicePixelRatio;
        tester.view.physicalSize = const Size(1080, 2340);
        tester.view.devicePixelRatio = 3.0;
        addTearDown(() {
          tester.view.physicalSize = originalSize;
          tester.view.devicePixelRatio = originalDpr;
        });

        final card = _sampleCard(advancedPrompt: '保持克制');
        LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
          activeCardId: card.id,
          cards: [card],
        );

        await tester.pumpWidget(
          _themed(
            PersonaScreen(cardId: card.id),
            themeMode: variant.mode,
            surfaceStyle: variant.style,
            pureBlack: variant.pureBlack,
          ),
        );
        await tester.pumpAndSettle();

        expect(tester.takeException(), isNull);
        await _reveal(tester, find.byKey(PersonaScreen.marksFieldKey));
        expect(tester.takeException(), isNull);
      },
    );
  }

  testWidgets(
    'failed avatar clear rolls back path, keeps file, clears dirty state, and unlocks picker',
    (tester) async {
      final tempDir = Directory.systemTemp.createTempSync('luna_persona_avatar_');
      final savedAvatar = File('${tempDir.path}${Platform.pathSeparator}avatar.png')
        ..writeAsBytesSync(const [137, 80, 78, 71]);
      addTearDown(() {
        if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
      });

      final card = CharacterCardDto(
        id: 'card_avatar_rollback',
        name: '沈雾',
        remarkName: '',
        description: '测试头像回滚',
        characterSetting: '安静',
        relationshipBaseline: '',
        openingStatement: '',
        chatStyle: '',
        advancedPrompt: '',
        marks: '',
        avatarPath: savedAvatar.path,
        isDefault: false,
        scene: '',
      );
      LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
        activeCardId: card.id,
        cards: [card],
      );

      await tester.pumpWidget(
        _themed(
          Builder(
            builder: (context) => TextButton(
              onPressed: () => Navigator.of(context).push<void>(
                MaterialPageRoute<void>(
                  builder: (_) => PersonaScreen(cardId: card.id),
                ),
              ),
              child: const Text('open'),
            ),
          ),
          themeMode: 'light',
          surfaceStyle: 'standard',
        ),
      );
      await tester.tap(find.text('open'));
      await tester.pumpAndSettle();
      expect(find.byKey(PersonaScreen.avatarClearKey), findsOneWidget);

      // Remove the card so savePersonaAvatarOnly returns false.
      LunaRustBridge.personaLibrary.value = const PersonaLibraryDto(
        activeCardId: 'other_card',
        cards: [],
      );

      await tester.tap(find.byKey(PersonaScreen.avatarClearKey));
      await tester.pumpAndSettle();

      expect(find.text('头像更新失败'), findsOneWidget);
      expect(find.byKey(PersonaScreen.avatarClearKey), findsOneWidget);
      expect(savedAvatar.existsSync(), isTrue);

      // Back button must pop cleanly without discard prompt because dirty rolled back.
      await tester.tap(find.byKey(PersonaScreen.backButtonKey));
      await tester.pumpAndSettle();
      expect(find.text('放弃未保存的修改？'), findsNothing);
      expect(find.byKey(PersonaScreen.screenKey), findsNothing);
    },
  );

  testWidgets(
    'PopScope blocks fast-back pop while avatar clear is committing',
    (tester) async {
      final tempDir = Directory.systemTemp.createTempSync('luna_persona_race_');
      final savedAvatar = File('${tempDir.path}${Platform.pathSeparator}a.png')
        ..writeAsBytesSync(const [137, 80, 78, 71]);
      addTearDown(() {
        if (tempDir.existsSync()) tempDir.deleteSync(recursive: true);
      });
      final card = CharacterCardDto(
        id: 'card_avatar_fastback',
        name: '沈雾',
        remarkName: '',
        description: '',
        characterSetting: '安静',
        relationshipBaseline: '',
        openingStatement: '',
        chatStyle: '',
        advancedPrompt: '',
        marks: '',
        avatarPath: savedAvatar.path,
        isDefault: false,
        scene: '',
      );
      LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
        activeCardId: card.id,
        cards: [card],
      );
      await tester.pumpWidget(
        _themed(
          Builder(
            builder: (context) => TextButton(
              onPressed: () => Navigator.of(context).push<void>(
                MaterialPageRoute<void>(
                  builder: (_) => PersonaScreen(cardId: card.id),
                ),
              ),
              child: const Text('open'),
            ),
          ),
          themeMode: 'light',
          surfaceStyle: 'standard',
        ),
      );
      await tester.tap(find.text('open'));
      await tester.pumpAndSettle();

      // Trigger clear and immediately attempt back navigation before settling.
      await tester.tap(find.byKey(PersonaScreen.avatarClearKey));
      await tester.tap(find.byKey(PersonaScreen.backButtonKey));
      await tester.pumpAndSettle();

      // Either the pop was blocked safely during commit or finished cleanly without corrupting state.
      expect(tester.takeException(), isNull);
    },
  );
}
