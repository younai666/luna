import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/customize_screen.dart';
import 'package:luna/screens/luna_chat_list_screen.dart';
import 'package:luna/screens/persona_screen.dart';
import 'package:luna/screens/role_settings_screen.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_icons.dart';

import 'support/private_chat_fixture.dart';

const List<int> _kPng = <int>[
  0x89,
  0x50,
  0x4E,
  0x47,
  0x0D,
  0x0A,
  0x1A,
  0x0A,
  0x00,
  0x00,
  0x00,
  0x0D,
  0x49,
  0x48,
  0x44,
  0x52,
  0x00,
  0x00,
  0x00,
  0x01,
  0x00,
  0x00,
  0x00,
  0x01,
  0x08,
  0x06,
  0x00,
  0x00,
  0x00,
  0x1F,
  0x15,
  0xC4,
  0x89,
  0x00,
  0x00,
  0x00,
  0x0A,
  0x49,
  0x44,
  0x41,
  0x54,
  0x78,
  0x9C,
  0x63,
  0x00,
  0x01,
  0x00,
  0x00,
  0x05,
  0x00,
  0x01,
  0x0D,
  0x0A,
  0x2D,
  0xB4,
  0x00,
  0x00,
  0x00,
  0x00,
  0x49,
  0x45,
  0x4E,
  0x44,
  0xAE,
  0x42,
  0x60,
  0x82,
];

Finder _chevrons() => find.byWidgetPredicate(
  (w) => w is LunaGlyph && w.drawsSameGlyph(const LunaGlyph.chevronRight()),
);

void main() {
  test('legacy history and quoted photo drafts survive an interrupted conversation merge', () async {
    final tempRoot = Directory.systemTemp.createTempSync('luna_merge_unit_');
    LunaChatStorage.storageDirOverride = tempRoot.path;
    addTearDown(() {
      LunaChatStorage.resetForTest();
      if (tempRoot.existsSync()) tempRoot.deleteSync(recursive: true);
    });

    final srcPhoto = File('${tempRoot.path}/pic.png')..writeAsBytesSync(_kPng);
    final promotedA = await LunaChatStorage.persistConversationPhotos(
      conversationId: 'chat_1',
      photos: [LunaPickedPhoto(path: srcPhoto.path, name: 'pic.png')],
    );

    final legacy = LunaChatHistorySnapshot(
      conversations: const [
        LunaConversationSummary(
          id: 'chat_1',
          title: '旧会话A',
          isPinned: true,
          characterCardId: null, // Legacy default card!
        ),
        LunaConversationSummary(
          id: 'chat_2',
          title: '旧会话B',
          isArchived: true,
          characterCardId: 'luna_default',
        ),
        LunaConversationSummary(
          id: 'chat_3',
          title: '单会话角色',
          characterCardId: 'role_solo',
        ),
      ],
      messagesByConversation: {
        'chat_1': [
          LunaChatMessage(
            id: 'msg_1',
            sender: LunaMessageSender.user,
            text: '早安',
            photos: promotedA,
            sentAtMs: 1000,
          ),
          const LunaChatMessage(
            id: 'msg_2',
            sender: LunaMessageSender.ai,
            text: '早安呀',
            replyToMessageId: 'msg_1',
            sentAtMs: 2000,
          ),
        ],
        'chat_2': [
          // Intentionally collides with msg_1!
          const LunaChatMessage(
            id: 'msg_1',
            sender: LunaMessageSender.user,
            text: '午安',
            replyGroupId: 'msg_1',
            sentAtMs: 3000,
          ),
          const LunaChatMessage(
            id: 'msg_2',
            sender: LunaMessageSender.ai,
            text: '午安回复',
            replyToMessageId: 'msg_1',
            replyGroupId: 'msg_1',
            replyTurnId: 'msg_1',
            reactionEmoji: '✨',
            sentAtMs: 4000,
          ),
        ],
        'chat_3': const [
          LunaChatMessage(
            id: 'msg_1',
            sender: LunaMessageSender.user,
            text: '单独角色消息',
            sentAtMs: 5000,
          ),
        ],
      },
      activeConversationId: 'chat_2',
      conversationSeq: 3,
      messageSeq: 2,
    );

    final merged = LunaChatStorage.consolidateByCharacterCard(
      legacy,
      defaultCardId: 'luna_default',
    );

    expect(merged.changed, isTrue);
    // Solo character keeps its original conversation ID untouched!
    final soloConv = merged.snapshot.conversations.firstWhere(
      (c) => c.characterCardId == 'role_solo',
    );
    expect(soloConv.id, 'chat_3');

    // Default character merged into a fresh conversation ID (`chat_4`) to protect SQLite observations.
    final defaultConv = merged.snapshot.conversations.firstWhere(
      (c) => c.characterCardId == 'luna_default',
    );
    expect(defaultConv.id, 'chat_4');
    expect(defaultConv.isPinned, isTrue);
    expect(defaultConv.isArchived, isFalse);
    expect(
      merged.mergedSourceIdsByTarget['chat_4'],
      containsAll(['chat_1', 'chat_2']),
    );

    final defaultMsgs = merged.snapshot.messagesByConversation['chat_4']!;
    expect(defaultMsgs.map((m) => m.text).toList(), [
      '早安',
      '早安呀',
      '午安',
      '午安回复',
    ]);
    // No duplicate IDs, and both replyToMessageId links point to their own source messages.
    expect(defaultMsgs.map((m) => m.id).toSet().length, 4);
    expect(defaultMsgs[1].replyToMessageId, defaultMsgs[0].id);
    expect(defaultMsgs[3].replyToMessageId, defaultMsgs[2].id);
    expect(defaultMsgs[2].replyGroupId, defaultMsgs[2].id);
    expect(defaultMsgs[3].replyGroupId, defaultMsgs[2].id);
    expect(defaultMsgs[3].replyTurnId, defaultMsgs[2].id);
    expect(defaultMsgs[3].reactionEmoji, '✨');

    expect(await seedPrivateHistory(legacy), isTrue);
    final drafts = LunaComposerDrafts();
    await drafts.restore(legacy);
    final stagedPhoto = await drafts.stagePhoto(
      LunaPickedPhoto(path: srcPhoto.path, name: 'draft.png'),
    );
    final earlierPhoto = await drafts.stagePhoto(
      LunaPickedPhoto(path: srcPhoto.path, name: 'earlier-draft.png'),
    );
    drafts.update(
      LunaComposerDrafts.chatScope('chat_1'),
      text: '旧会话里的另一份草稿',
      quoteId: 'msg_1',
      photos: [earlierPhoto],
    );
    drafts.update(
      LunaComposerDrafts.chatScope('chat_2'),
      text: '接着午安这句聊',
      quoteId: 'msg_1',
      photos: [stagedPhoto],
    );
    await drafts.flush();
    privateChatFixture(tempRoot.path).beforeCommit = (_) async {
      throw '单聊写入失败';
    };
    await expectLater(
      drafts.commitConversationMerge(legacy, merged),
      throwsA('无法合并旧版单聊记录'),
    );
    privateChatFixture(tempRoot.path).beforeCommit = null;

    // A fresh process still sees the original draft and history.
    LunaChatStorage.resetForTest();
    LunaChatStorage.storageDirOverride = tempRoot.path;
    final legacyHistory = await readPrivateHistory();
    expect(legacyHistory?.conversations.map((chat) => chat.id), [
      'chat_1',
      'chat_2',
      'chat_3',
    ]);
    final resumed = LunaComposerDrafts();
    await resumed.restore(legacyHistory);
    final oldDraft = resumed[LunaComposerDrafts.chatScope('chat_2')]!;
    expect(oldDraft.text, '接着午安这句聊');
    expect(oldDraft.quoteId, 'msg_1');
    expect(oldDraft.photos, [stagedPhoto]);
    await resumed.flush();
    expect(File(stagedPhoto.path).existsSync(), isTrue);

    // A restart after the history commit, before draft cleanup, selects the new scope.
    await resumed.commitConversationMerge(legacy, merged);
    final committed = await readPrivateHistory();
    final restoredDrafts = LunaComposerDrafts();
    await restoredDrafts.restore(committed);
    final draft = restoredDrafts[LunaComposerDrafts.chatScope('chat_4')]!;
    expect(draft.text, '接着午安这句聊');
    expect(draft.quoteId, defaultMsgs[2].id);
    expect(draft.photos, [stagedPhoto]);
    final earlierDraft = restoredDrafts['merged/chat_4/chat_1']!;
    expect(earlierDraft.text, '旧会话里的另一份草稿');
    expect(earlierDraft.quoteId, defaultMsgs[0].id);
    expect(earlierDraft.photos, [earlierPhoto]);
    await restoredDrafts.flush();
    expect(File(stagedPhoto.path).existsSync(), isTrue);
    expect(File(earlierPhoto.path).existsSync(), isTrue);
    await restoredDrafts.forgetConversation('chat_4');
    expect(File(stagedPhoto.path).existsSync(), isFalse);
    expect(File(earlierPhoto.path).existsSync(), isFalse);

    final historyPhoto =
        committed!.messagesByConversation['chat_4']!.first.photos.single;
    expect(historyPhoto.path, promotedA.single.path);
    expect(File(historyPhoto.path).readAsBytesSync(), _kPng);
    await LunaChatStorage.deleteConversationMedia(
      'chat_4',
      deletedMessages: defaultMsgs,
    );
    expect(File(promotedA.first.path).existsSync(), isFalse);
  });

  test(
    'formatLunaChatListTime formats today, yesterday, weekday, and date',
    () {
      final now = DateTime(2026, 6, 10, 15, 30); // Wednesday
      expect(
        formatLunaChatListTime(
          DateTime(2026, 6, 10, 3, 5).millisecondsSinceEpoch,
          now: now,
        ),
        '凌晨3:05',
      );
      expect(
        formatLunaChatListTime(
          DateTime(2026, 6, 10, 14, 9).millisecondsSinceEpoch,
          now: now,
        ),
        '14:09',
      );
      expect(
        formatLunaChatListTime(
          DateTime(2026, 6, 9, 20, 0).millisecondsSinceEpoch,
          now: now,
        ),
        '昨天',
      );
      expect(
        formatLunaChatListTime(
          DateTime(2026, 6, 7, 10, 0).millisecondsSinceEpoch,
          now: now,
        ),
        '周日',
      );
      expect(
        formatLunaChatListTime(
          DateTime(2026, 5, 20, 10, 0).millisecondsSinceEpoch,
          now: now,
        ),
        '5月20日',
      );
    },
  );

  testWidgets(
    'LunaCharacterAvatar renders circular avatar with monogram fallback',
    (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: const Scaffold(
            body: Center(
              child: LunaCharacterAvatar(
                cardId: 'card_1',
                displayName: '小月亮',
                avatarPath: '',
                size: 48,
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byType(ClipOval), findsOneWidget);
      expect(find.text('小'), findsOneWidget);
    },
  );

  testWidgets(
    'Right chevrons in Settings, RoleSettings, PersonaCollection, MemoryCollection, and Customize align strictly to the same right x-edge',
    (tester) async {
      final original = LunaRustBridge.personaLibrary.value;
      final defaultCard = original.cards.first;
      LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
        activeCardId: defaultCard.id,
        cards: [
          defaultCard,
          const CharacterCardDto(
            id: 'align_role',
            name: '超级长名字测试角色',
            remarkName: '',
            description: '副标题',
            characterSetting: '',
            relationshipBaseline: '',
            openingStatement: '',
            chatStyle: '',
            advancedPrompt: '',
            marks: '',
            avatarPath: '',
            isDefault: false,
            scene: '',
          ),
        ],
      );
      addTearDown(() => LunaRustBridge.personaLibrary.value = original);

      Future<void> expectAllChevronsAligned(Widget page) async {
        await tester.pumpWidget(
          MaterialApp(theme: buildLunaTheme(), home: page),
        );
        await tester.pumpAndSettle();
        final chevrons = _chevrons();
        final count = chevrons.evaluate().length;
        expect(count, greaterThanOrEqualTo(2));
        final firstRight = tester.getRect(chevrons.first).right;
        for (int i = 1; i < count; i++) {
          expect(
            tester.getRect(chevrons.at(i)).right,
            closeTo(firstRight, 0.5),
          );
        }
      }

      await expectAllChevronsAligned(const SettingsScreen(embeddedInTab: true));
      await expectAllChevronsAligned(
        RoleSettingsScreen(cardId: defaultCard.id),
      );
      await expectAllChevronsAligned(const PersonaCollectionScreen());
      await expectAllChevronsAligned(const MemoryCollectionScreen());
      await expectAllChevronsAligned(CustomizeScreen(cardId: defaultCard.id));
    },
  );

  testWidgets(
    'Top-right plus opens Liquid Glass dropdown island with 添加角色 & 发起群聊, and deferred add-role only creates on confirm with live-synced avatar name',
    (tester) async {
      final original = LunaRustBridge.personaLibrary.value;
      addTearDown(() => LunaRustBridge.personaLibrary.value = original);
      final initialCount = original.cards.length;

      bool openAddTriggered = false;
      bool openGroupTriggered = false;
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(),
          home: Builder(
            builder: (context) => LunaChatListScreen(
              conversations: const [],
              conversationPreview: (_) => (message: null, lastAtMs: null),
              draftPreviewFor: (_) => null,
              onOpenRole: (_) {},
              onCreateRole: () {
                openAddTriggered = true;
                Navigator.of(context).push<bool>(
                  MaterialPageRoute<bool>(
                    builder: (_) => const PersonaScreen(isCreating: true),
                  ),
                );
              },
              onTogglePinRole: (_) {},
              onClearRoleChat: (_) async {},
              onDeleteRole: (_) async {},
              onCreateGroup: () => openGroupTriggered = true,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Tap '+' -> Liquid Glass island opens with both items (no card created yet).
      await tester.tap(find.byKey(LunaChatListScreen.plusButtonKey));
      await tester.pumpAndSettle();
      expect(find.byKey(LunaChatListScreen.plusMenuKey), findsOneWidget);
      expect(find.text('添加角色'), findsOneWidget);
      expect(find.text('发起群聊'), findsOneWidget);
      expect(LunaRustBridge.personaLibrary.value.cards.length, initialCount);

      // The menu retracts before invoking the create-group route callback.
      await tester.tap(find.text('发起群聊'));
      await tester.pumpAndSettle();
      expect(find.byKey(LunaChatListScreen.plusMenuKey), findsNothing);
      expect(openGroupTriggered, isTrue);
      expect(openAddTriggered, isFalse);

      // Tapping '添加角色' opens PersonaScreen(isCreating: true) without creating a card.
      await tester.tap(find.byKey(LunaChatListScreen.plusButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.text('添加角色'));
      await tester.pumpAndSettle();
      expect(openAddTriggered, isTrue);
      expect(find.byKey(PersonaScreen.screenKey), findsOneWidget);
      expect(find.text('添加角色'), findsOneWidget);
      expect(find.text('角色头像'), findsNothing);
      expect(find.text('默认圆形首字头像'), findsNothing);
      expect(find.text('已设置自定义头像'), findsNothing);
      expect(LunaRustBridge.personaLibrary.value.cards.length, initialCount);

      // Typing in 角色名称 updates the top avatar card title in real time.
      await tester.enterText(find.byKey(PersonaScreen.nameFieldKey), '星奈');
      await tester.pump();
      final Text titleWidget = tester.widget<Text>(
        find.byKey(PersonaScreen.avatarTitleKey),
      );
      expect(titleWidget.data, '星奈');

      // Cancelling back prompts discard confirmation and does NOT create any character card.
      await tester.tap(find.byKey(PersonaScreen.backButtonKey));
      await tester.pumpAndSettle();
      expect(find.text('放弃未保存的修改？'), findsOneWidget);
      await tester.tap(find.text('放弃修改'));
      await tester.pumpAndSettle();
      expect(LunaRustBridge.personaLibrary.value.cards.length, initialCount);

      // Reopen via '+' -> '添加角色', type name, and confirm -> card is created!
      await tester.tap(find.byKey(LunaChatListScreen.plusButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(find.text('添加角色'));
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(PersonaScreen.nameFieldKey), '桃子');
      await tester.pump();
      await tester.tap(find.byKey(PersonaScreen.saveButtonKey));
      await tester.pumpAndSettle();
      expect(
        LunaRustBridge.personaLibrary.value.cards.length,
        initialCount + 1,
      );
      expect(
        LunaRustBridge.personaLibrary.value.cards.any((c) => c.name == '桃子'),
        isTrue,
      );
    },
  );
}
