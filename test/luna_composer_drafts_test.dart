import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/main.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/luna_liquid_sidebar.dart';

import 'support/luna_test_io.dart';

const _chats = [
  LunaConversationSummary(
    id: 'chat_1',
    title: '第一会话',
    characterCardId: 'first',
  ),
  LunaConversationSummary(
    id: 'chat_2',
    title: '第二会话',
    characterCardId: 'first',
  ),
];
const _quote = LunaChatMessage(
  id: 'msg_1',
  sender: LunaMessageSender.ai,
  text: '引用原文',
);
const _otherQuote = LunaChatMessage(
  id: 'msg_2',
  sender: LunaMessageSender.ai,
  text: '另一条原文',
);
const _role = 'role/first';
const _otherRole = 'role/second';
const _chat = 'chat/chat_1';
const _otherChat = 'chat/chat_2';
final _input = find.byType(TextField);

CharacterCardDto _roleCard(String id) => CharacterCardDto(
  id: id,
  name: id,
  remarkName: '',
  description: '',
  characterSetting: '',
  openingStatement: '',
  chatStyle: '',
  advancedPrompt: '',
  marks: '',
  isDefault: false,
);

void _setRole(String id) {
  LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
    activeCardId: id,
    cards: [_roleCard('first'), _roleCard('second')],
  );
}

LunaChatHistorySnapshot _history({
  String? active = 'chat_1',
  List<LunaConversationSummary> conversations = _chats,
  Map<String, List<LunaChatMessage>> messages = const {
    'chat_1': [_quote],
    'chat_2': [_otherQuote],
  },
  Map<String, int> sent = const {},
}) => LunaChatHistorySnapshot(
  conversations: conversations,
  messagesByConversation: messages,
  activeConversationId: active,
  conversationSeq: 2,
  messageSeq: 2,
  sentComposerDrafts: sent,
);

Future<void> _mount(WidgetTester tester, {bool wait = true}) async {
  await tester.pumpWidget(
    MaterialApp(theme: buildLunaTheme(), home: const LunaHomePage()),
  );
  if (wait) await waitForComposer(tester);
  await tester.pump();
}

Future<void> _newChat(WidgetTester tester) async {
  await tester.tap(find.byKey(LunaHomePage.topNewChatButtonKey));
  await tester.pumpAndSettle();
}

Future<void> _selectChat(WidgetTester tester, String title) async {
  await tester.tap(find.byKey(LunaHomePage.topSidebarButtonKey));
  await tester.pumpAndSettle();
  await tester.tap(
    find.descendant(
      of: find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
      matching: find.text(title),
    ),
  );
  await tester.pumpAndSettle();
}

Future<void> _lifecycle(WidgetTester tester, AppLifecycleState state) =>
    tester.binding.defaultBinaryMessenger.handlePlatformMessage(
      SystemChannels.lifecycle.name,
      SystemChannels.lifecycle.codec.encodeMessage(state.toString()),
      (_) {},
    );

String _text(WidgetTester tester) =>
    tester.widget<TextField>(_input).controller!.text;

void main() {
  late Directory storage;
  late File manifest;
  late File pickedFile;

  Map<String, dynamic> onDisk() => manifest.existsSync()
      ? jsonDecode(manifest.readAsStringSync()) as Map<String, dynamic>
      : {};

  setUp(() {
    storage = Directory.systemTemp.createTempSync('luna_composer_');
    LunaChatStorage.storageDirOverride = storage.path;
    manifest = File('${storage.path}/luna_core/composer_drafts.json');
    pickedFile = File('${storage.path}/picked.png')
      ..writeAsBytesSync(
        base64Decode(
          'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMB/6OPqA0AAAAASUVORK5CYII=',
        ),
      );
    final persona = LunaRustBridge.personaLibrary.value;
    _setRole('first');
    addTearDown(() {
      LunaRustBridge.personaLibrary.value = persona;
      LunaChatStorage.resetForTest();
      storage.deleteSync(recursive: true);
    });
  });

  Future<LunaPickedPhoto> stage(LunaComposerDrafts drafts, String name) =>
      drafts.stagePhoto(LunaPickedPhoto(path: pickedFile.path, name: name));

  testWidgets(
    'isolates role and chat drafts and flushes on background and page exit',
    (tester) async {
      await tester.runAsync(() => LunaChatStorage.save(_history()));
      await _mount(tester);

      const chatText = '  第一行\n第二行  ';
      await tester.enterText(_input, chatText);
      await _selectChat(tester, '第二会话');
      expect(_text(tester), isEmpty);
      await tester.enterText(_input, '第二会话的草稿');
      await _newChat(tester);
      expect(_text(tester), isEmpty);
      await tester.enterText(_input, '第一个角色的草稿');
      _setRole('second');
      await tester.pumpAndSettle();
      expect(_text(tester), isEmpty);
      expect((await readDurableDrafts(tester))[_role]?.text, '第一个角色的草稿');

      await tester.enterText(_input, '等一下');
      await tester.pump(const Duration(milliseconds: 200));
      await tester.enterText(_input, '停下来后自动保存');
      await tester.pump(const Duration(milliseconds: 200));
      expect((await readDurableDrafts(tester))[_otherRole], isNull);
      await tester.pump(const Duration(milliseconds: 160));
      expect((await readDurableDrafts(tester))[_otherRole]?.text, '停下来后自动保存');

      await tester.enterText(_input, '进入后台前的修改');
      await _lifecycle(tester, AppLifecycleState.paused);
      expect((await readDurableDrafts(tester))[_otherRole]?.text, '进入后台前的修改');
      await _lifecycle(tester, AppLifecycleState.resumed);

      await _selectChat(tester, '第一会话');
      expect(_text(tester), chatText);
      _setRole('first');
      await tester.pump();
      expect(_text(tester), chatText);
      await _newChat(tester);
      expect(_text(tester), '第一个角色的草稿');
      await tester.enterText(_input, '离开页面前的修改');
      await tester.pumpWidget(const SizedBox.shrink());
      expect((await readDurableDrafts(tester))[_role]?.text, '离开页面前的修改');

      await _mount(tester);
      expect(_text(tester), '离开页面前的修改');
      _setRole('second');
      await tester.pump();
      expect(_text(tester), '进入后台前的修改');
      await _selectChat(tester, '第二会话');
      expect(_text(tester), '第二会话的草稿');
      await tester.pumpWidget(const SizedBox.shrink());
      await readDurableDrafts(tester);
    },
  );

  testWidgets(
    'startup typing wins and rejected send preserves the draft until manual clear',
    (tester) async {
      final history = _history(
        conversations: [
          _chats.first.copyWith(characterCardId: 'deleted-role'),
          _chats.last,
        ],
      );
      late LunaPickedPhoto photo;
      await tester.runAsync(() async {
        expect(await LunaChatStorage.save(history), isTrue);
        final drafts = LunaComposerDrafts();
        await drafts.restore(history);
        photo = await stage(drafts, 'picked.png');
        drafts.update(
          _chat,
          text: '磁盘上的旧文本',
          quoteId: _quote.id,
          photos: [photo],
        );
        await drafts.flush();
      });

      await _mount(tester, wait: false);
      expect(
        tester
            .widget<LiquidGlassInputBar>(find.byType(LiquidGlassInputBar))
            .onSubmit,
        isNull,
      );
      await tester.enterText(_input, '读取结束前的新输入');
      await waitForComposer(tester);
      await tester.pumpAndSettle();
      expect(_text(tester), '读取结束前的新输入');
      expect(find.byKey(LiquidGlassInputBar.replyPreviewKey), findsOneWidget);
      expect(find.byKey(LiquidGlassInputBar.photoStripKey), findsOneWidget);

      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      await tester.pumpAndSettle();
      expect(_text(tester), '读取结束前的新输入');
      expect((await readDurableDrafts(tester))[_chat]?.text, '读取结束前的新输入');
      expect(File(photo.path).existsSync(), isTrue);

      await tester.pump(const Duration(milliseconds: 2700));
      await tester.pumpAndSettle();
      await tester.longPress(_input);
      await tester.pumpAndSettle();
      await tester.tap(find.text('清空'));
      await tester.pumpAndSettle();
      expect(_text(tester), isEmpty);
      expect(find.byKey(LiquidGlassInputBar.replyPreviewKey), findsNothing);
      expect(find.byKey(LiquidGlassInputBar.photoStripKey), findsNothing);
      expect((await readDurableDrafts(tester))[_chat], isNull);
      expect(File(photo.path).existsSync(), isFalse);
      expect(pickedFile.existsSync(), isTrue);
      await tester.pumpWidget(const SizedBox.shrink());
      await _mount(tester);
      expect(_text(tester), isEmpty);
    },
  );

  testWidgets(
    'pending photos follow their draft and cannot reattach after send',
    (tester) async {
      const channel = MethodChannel('com.luna.luna/media');
      final results = List.generate(2, (_) => Completer<Map<String, String>>());
      var calls = 0;
      final messenger =
          TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(channel, (call) {
        expect(call.method, 'pickPhoto');
        return results[calls++].future;
      });
      addTearDown(() => messenger.setMockMethodCallHandler(channel, null));

      Future<void> pick() async {
        await tester.tap(find.byKey(LiquidGlassInputBar.plusButtonKey));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(LiquidGlassInputBar.photoActionKey));
      }

      final strip = find.byKey(LiquidGlassInputBar.photoStripKey);
      await _mount(tester);
      await tester.enterText(_input, '切换前的文字');
      await pick();
      _setRole('second');
      await tester.pumpAndSettle();
      results[0].complete({'path': pickedFile.path, 'name': 'picked.png'});
      await tester.pumpAndSettle();
      expect(_text(tester), isEmpty);
      expect(strip, findsNothing);
      _setRole('first');
      await tester.pump();
      await pumpUntilIo(tester, () => strip.evaluate().isNotEmpty);
      expect(_text(tester), '切换前的文字');
      final photo = (await readDurableDrafts(tester))[_role]!.photos.single;

      await pick();
      expect(calls, 2);
      await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
      results[1].complete({'path': pickedFile.path, 'name': 'late.png'});
      await tester.pumpAndSettle();
      expect(strip, findsNothing);
      await _newChat(tester);
      expect(_text(tester), isEmpty);
      expect((await readDurableDrafts(tester))[_role], isNull);
      expect(File(photo.path).existsSync(), isTrue);

      await tester.pumpWidget(const SizedBox.shrink());
      await _mount(tester);
      expect(_text(tester), isEmpty);
      expect(strip, findsNothing);
    },
  );

  test(
    'a failed history read leaves the preloaded draft file intact',
    () async {
      const original =
          '{"chat/chat_1":{"revision":7,"text":"Keep this draft"}}';
      await manifest.parent.create(recursive: true);
      await manifest.writeAsString(original);
      final history = Completer<LunaChatHistorySnapshot?>();
      final drafts = LunaComposerDrafts();
      final restore = expectLater(
        drafts.restore(history.future),
        throwsStateError,
      );
      history.completeError(StateError('History unavailable'));
      await restore;
      expect(drafts[_chat], isNull);

      drafts.update(
        _chat,
        text: 'Unscoped edit',
        quoteId: null,
        photos: const [],
      );
      await drafts.flush();
      expect(await manifest.readAsString(), original);
    },
  );

  test('restore drops an evicted photo and recalled or deleted quote IDs independently', () async {
    final drafts = LunaComposerDrafts();
    await drafts.restore(_history());
    final kept = await stage(drafts, 'kept.png');
    final evicted = await stage(drafts, 'evicted.png');
    drafts.update(
      _chat,
      text: 'Keep the caption',
      quoteId: _quote.id,
      photos: [kept, evicted],
    );
    drafts.update(
      _otherChat,
      text: 'Keep this draft too',
      quoteId: _otherQuote.id,
      photos: [],
    );
    drafts.update(
      _role,
      text: 'Unrelated role draft',
      quoteId: null,
      photos: [],
    );
    await drafts.flush();
    await File(evicted.path).delete();

    final restored = LunaComposerDrafts();
    await restored.restore(
      _history(
        messages: {
          'chat_1': [_quote.copyWith(recall: (text: _quote.text, atMs: 10))],
          'chat_2': [],
        },
      ),
    );
    await restored.flush();
    expect(restored[_chat]?.text, 'Keep the caption');
    expect(restored[_chat]?.quoteId, isNull);
    expect(restored[_chat]?.photos, [kept]);
    expect(restored[_otherChat]?.text, 'Keep this draft too');
    expect(restored[_otherChat]?.quoteId, isNull);
    expect(restored[_role]?.text, 'Unrelated role draft');
    expect(onDisk()[_chat]?['photos'], hasLength(1));
    expect(onDisk()[_chat]?.containsKey('quoteId'), isFalse);
  });

  test('history acknowledges a send across restart and cleanup keeps adopted photos', () async {
    final drafts = LunaComposerDrafts();
    await drafts.restore(null);
    final sentPhoto = await stage(drafts, 'sent.png');
    final removedPhoto = await stage(drafts, 'removed.png');
    drafts.update(
      _role,
      text: 'Sent caption',
      quoteId: null,
      photos: [sentPhoto, removedPhoto],
    );
    await drafts.flush();
    drafts.update(
      _role,
      text: 'Sent caption',
      quoteId: null,
      photos: [sentPhoto],
    );
    final removal = drafts.flush();
    final revision = drafts.markSent(_role)!;
    final sentMessage = LunaChatMessage(
      id: 'msg_1',
      sender: LunaMessageSender.user,
      text: 'Sent caption',
      photos: [sentPhoto],
    );
    expect(
      await LunaChatStorage.save(
        _history(
          messages: {
            'chat_1': [sentMessage],
          },
          sent: drafts.sentRevisions,
        ),
      ),
      isTrue,
    );
    await removal;

    final afterCommit = LunaComposerDrafts();
    await afterCommit.restore(await LunaChatStorage.load());
    expect(onDisk().containsKey(_role), isTrue);
    expect(afterCommit[_role], isNull);
    expect(File(sentPhoto.path).existsSync(), isTrue);
    expect(File(removedPhoto.path).existsSync(), isFalse);

    final nextPhoto = await stage(drafts, 'next.png');
    drafts.update(
      _role,
      text: 'New typing',
      quoteId: null,
      photos: [nextPhoto],
    );
    await drafts.confirmSent(_role, revision);
    final nextStart = LunaComposerDrafts();
    await nextStart.restore(await LunaChatStorage.load());
    expect(nextStart[_role]?.text, 'New typing');
    expect(nextStart[_role]?.photos, [nextPhoto]);

    await LunaChatStorage.deleteConversationMedia(
      'chat_1',
      deletedMessages: [sentMessage],
    );
    expect(File(sentPhoto.path).existsSync(), isFalse);
    expect(File(nextPhoto.path).existsSync(), isTrue);
    expect(pickedFile.existsSync(), isTrue);
  });
}
