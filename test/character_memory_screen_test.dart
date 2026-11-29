import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:luna/screens/character_memory_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/widgets/luna_cute_controls.dart';

CharacterCardDto _role(String id, String name) => CharacterCardDto(
  id: id,
  name: name,
  remarkName: '',
  description: '',
  characterSetting: '',
  openingStatement: '',
  chatStyle: '',
  advancedPrompt: '',
  marks: '',
  isDefault: false,
);

Future<void> _selectRole(WidgetTester tester, String name) async {
  await tester.tap(find.byKey(LunaCurrentPersonaDropletBar.defaultBarKey));
  await tester.pumpAndSettle();
  final option = find.descendant(
    of: find.byKey(LunaCurrentPersonaDropletBar.dropletListKey),
    matching: find.text(name),
  );
  await tester.ensureVisible(option);
  await tester.tap(option);
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('memory view isolates roles and lists each active note once', (
    tester,
  ) async {
    final first = _role('mem_screen_first', '星河');
    final second = _role('mem_screen_second', '山茶');
    await LunaRustBridge.saveCharacterCardEntry(first, setActive: true);
    await LunaRustBridge.saveCharacterCardEntry(second, setActive: false);
    await LunaRustBridge.saveMemoryEntry(
      cardId: first.id,
      content: '每年秋天去海边',
      importance: 4,
      pinned: true,
    );
    await LunaRustBridge.saveMemoryEntry(
      cardId: first.id,
      content: '早餐常喝热牛奶',
      importance: 3,
      pinned: false,
    );
    final firstVault = await LunaRustBridge.saveMemorySummary(
      cardId: first.id,
      summary: '规律生活，偏爱近海旅行。',
    );
    await LunaRustBridge.saveMemoryEntry(
      cardId: second.id,
      content: '周末练习烘焙',
      importance: 3,
      pinned: false,
    );
    await LunaRustBridge.saveMemorySummary(
      cardId: second.id,
      summary: '喜欢在家做点心。',
    );

    await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
    await tester.pumpAndSettle();
    expect(find.text('核心印象'), findsOneWidget);
    expect(find.text('记忆流'), findsOneWidget);
    for (final label in ['画像', '事实', '关系', '约定']) {
      expect(find.text(label), findsNothing);
    }
    final pinned = find.text('每年秋天去海边');
    final ordinary = find.text('早餐常喝热牛奶');
    expect(pinned, findsOneWidget);
    expect(
      tester.getTopLeft(pinned).dy,
      lessThan(tester.getTopLeft(ordinary).dy),
    );

    final newerVault = CharacterMemoryVaultDto(
      cardId: first.id,
      cardName: first.name,
      summary: '更新后的星河印象。',
      entries: [
        ...firstVault.entries,
        const MemoryEntryDto(
          id: 'superseded_note',
          content: '已失效的笔记',
          createdAtMs: 1,
          updatedAtMs: 1,
          importance: 3,
          pinned: false,
          active: false,
        ),
      ],
      updatedAtMs: firstVault.updatedAtMs + 1,
      totalTurnsIngested: firstVault.totalTurnsIngested,
    );
    LunaRustBridge.activeCharacterMemory.value = newerVault;
    await tester.pump();
    expect(find.text('更新后的星河印象。'), findsOneWidget);
    expect(find.text('已失效的笔记'), findsNothing);

    await _selectRole(tester, second.name);
    expect(LunaRustBridge.activeCharacterCard.id, first.id);
    expect(find.text('周末练习烘焙'), findsOneWidget);
    expect(pinned, findsNothing);

    // Simulate updates from the active chat while another role is visible.
    LunaRustBridge.activeCharacterMemory.value = firstVault;
    LunaRustBridge.activeCharacterMemory.value = newerVault;
    await tester.pump();
    expect(find.text('更新后的星河印象。'), findsNothing);
    expect(find.text('周末练习烘焙'), findsOneWidget);

    await tester.tap(find.byKey(CharacterMemoryScreen.clearAllKey));
    await tester.pumpAndSettle();
    expect(find.text('清空「山茶」的记忆？'), findsOneWidget);
    await tester.tap(find.text('清空'));
    await tester.pumpAndSettle();
    expect(find.text('暂无记忆'), findsOneWidget);
    await _selectRole(tester, first.name);
    expect(pinned, findsOneWidget);
  });

  testWidgets('editor scrolls to save with the keyboard open', (tester) async {
    final role = _role('mem_screen_editor', '纸月');
    await LunaRustBridge.saveCharacterCardEntry(role, setActive: true);
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(360, 560);
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetViewInsets);

    await tester.pumpWidget(const MaterialApp(home: CharacterMemoryScreen()));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(CharacterMemoryScreen.addButtonKey));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), '喜欢无糖乌龙茶。');
    tester.view.viewInsets = const FakeViewPadding(bottom: 375);
    await tester.pumpAndSettle();

    final save = find.widgetWithText(TextButton, '保存');
    await tester.ensureVisible(save);
    await tester.pumpAndSettle();
    expect(save.hitTestable(), findsOneWidget);
    expect(
      tester.widget<EditableText>(find.byType(EditableText)).focusNode.hasFocus,
      isTrue,
    );
    await tester.tap(save);
    tester.view.resetViewInsets();
    await tester.pumpAndSettle();
    expect(find.text('喜欢无糖乌龙茶。'), findsOneWidget);
    expect(tester.takeException(), isNull);

    await tester.tap(find.text('喜欢无糖乌龙茶。'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), '喜欢无糖茉莉茶。');
    await tester.tap(find.text('星标置顶'));
    await tester.tap(save);
    await tester.pumpAndSettle();
    final vault = await LunaRustBridge.loadMemoryVault(cardId: role.id);
    expect(vault.entries.single.content, '喜欢无糖茉莉茶。');
    expect(vault.entries.single.pinned, isTrue);
  });
}
