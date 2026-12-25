import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/semantics.dart' show SemanticsProperties;
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show PlatformInt64, PlatformInt64Util;
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/screens/luna_group_details_screen.dart';
import 'package:luna/screens/settings_screen.dart';
import 'package:luna/screens/luna_group_editor_screen.dart';
import 'package:luna/screens/luna_group_search_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_group_chats.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/src/rust/frb_generated.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_group_avatar.dart';
import 'package:luna/widgets/luna_glass_switch.dart';

import 'support/luna_test_io.dart';

import 'package:luna/widgets/luna_page_route.dart';

const _groupId = 'group_oak';
const _accent = Color(0xFF489CF1);
const _openKey = Key('open_group_fixture');

CharacterCardDto _card(int index, {String avatarPath = ''}) => CharacterCardDto(
  id: 'role_$index',
  name: '角色$index',
  remarkName: '',
  description: '角色定位$index',
  characterSetting: '',
  relationshipBaseline: '',
  openingStatement: '',
  chatStyle: '',
  advancedPrompt: '',
  marks: '',
  avatarPath: avatarPath,
  isDefault: index == 1,
  scene: '',
);

GroupMemberDto _member(String cardId, String nickname, [String role = '']) =>
    GroupMemberDto(
      cardId: cardId,
      nickname: nickname,
      roleSummary: role,
      joinedAtMs: PlatformInt64Util.from(1),
    );

GroupDetailsDto _group(
  List<GroupMemberDto> members, {
  String name = '橡树群',
  String announcement = '',
  String nickname = '',
}) => GroupDetailsDto(
  group: GroupSummaryDto(
    groupId: _groupId,
    name: name,
    announcement: announcement,
    userGroupNickname: nickname,
    createdAtMs: PlatformInt64Util.from(1),
    updatedAtMs: PlatformInt64Util.from(1),
    memberCount: members.length,
  ),
  members: members,
  effectiveUserName: nickname.isEmpty ? '你' : nickname,
);

class _GroupApi extends RustLibApi {
  ProactiveGroupConfigDto _config(bool enabled) => ProactiveGroupConfigDto(
    groupId: _groupId,
    enabled: enabled,
    dailyTargetWaves: 1,
    unreadBackoffLimit: 2,
    consecutiveUnread: 0,
    sentTodayCount: 0,
    pausedForUnread: false,
  );

  @override
  Future<List<ProactiveGroupConfigDto>>
  crateApiProactiveListProactiveGroupConfigs({
    required PlatformInt64 nowMs,
    required int localOffsetMinutes,
  }) async => [_config(true)];

  @override
  Future<ProactiveGroupConfigDto> crateApiProactiveSetGroupProactiveEnabled({
    required String groupId,
    required bool enabled,
    required PlatformInt64 nowMs,
    required int localOffsetMinutes,
  }) async => _config(enabled);

  GroupDetailsDto current = _group([
    _member('role_1', '角色一'),
    _member('role_2', '角色二'),
  ]);
  @override
  Future<List<GroupMessageDto>> crateApiGroupChatSearchGroupMessagesFiltered({
    required String groupId,
    required String query,
    String? senderCardId,
    required int limit,
  }) async => [];

  List<GroupMemberInput>? createdMembers;
  final removed = <String>[];
  final actions = <String>[];

  @override
  Future<GroupDetailsDto> crateApiGroupChatCreateChatGroup({
    required String name,
    required String announcement,
    required List<GroupMemberInput> members,
  }) async {
    createdMembers = members;
    return current = _group(
      [
        for (final item in members)
          _member(item.cardId, item.nickname, item.roleSummary),
      ],
      name: name,
      announcement: announcement,
    );
  }

  @override
  Future<GroupDetailsDto> crateApiGroupChatLoadChatGroup({
    required String groupId,
  }) async {
    expect(groupId, _groupId);
    return current;
  }

  @override
  Future<GroupMutationDto> crateApiGroupChatAddChatGroupMembersWithEvent({
    required String groupId,
    required List<GroupMemberInput> members,
    required int localOffsetMinutes,
  }) async {
    expect(groupId, _groupId);
    current = _group(
      [
        ...current.members,
        for (final member in members)
          _member(member.cardId, member.nickname, member.roleSummary),
      ],
      name: current.group.name,
      announcement: current.group.announcement,
    );
    return GroupMutationDto(details: current);
  }

  @override
  Future<GroupMutationDto> crateApiGroupChatRemoveChatGroupMembersWithEvent({
    required String groupId,
    required List<String> cardIds,
    required int localOffsetMinutes,
  }) async {
    expect(groupId, _groupId);
    removed.addAll(cardIds);
    current = _group(
      current.members
          .where((member) => !cardIds.contains(member.cardId))
          .toList(),
      name: current.group.name,
      announcement: current.group.announcement,
    );
    return GroupMutationDto(details: current);
  }

  @override
  Future<GroupMutationDto> crateApiGroupChatUpdateChatGroupWithEvent({
    required String groupId,
    required String name,
    required String announcement,
    required int localOffsetMinutes,
  }) async {
    expect(groupId, _groupId);
    current = _group(current.members, name: name, announcement: announcement);
    return GroupMutationDto(details: current);
  }

  @override
  Future<GroupDetailsDto> crateApiGroupChatSetGroupUserNickname({
    required String groupId,
    required String nickname,
  }) async => current = _group(
    current.members,
    name: current.group.name,
    announcement: current.group.announcement,
    nickname: nickname,
  );

  @override
  Future<void> crateApiGroupChatClearChatGroupHistory({
    required String groupId,
  }) async => actions.add('clear:$groupId');

  @override
  Future<void> crateApiGroupChatDeleteChatGroup({
    required String groupId,
  }) async => actions.add('delete:$groupId');

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void _enableRoles(int count) {
  LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
    activeCardId: 'role_1',
    cards: [for (var i = 1; i <= count; i++) _card(i)],
  );
}

Future<void> _open<T>(
  WidgetTester tester,
  Widget page,
  ValueChanged<T?> onClosed,
) async {
  tester.view.physicalSize = const Size(500, 1080);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(
    MaterialApp(
      theme: buildLunaTheme(accentColor: _accent),
      home: Builder(
        builder: (context) => Scaffold(
          body: Center(
            child: TextButton(
              key: _openKey,
              onPressed: () async {
                final result = await Navigator.of(context)
                    .push<T>(LunaGlassPageRoute<T>(builder: (_) => page));
                onClosed(result);
              },
              child: const Text('打开'),
            ),
          ),
        ),
      ),
    ),
  );
  await tester.tap(find.byKey(_openKey));
  await tester.pumpAndSettle();
}

SemanticsProperties _semantics(WidgetTester tester, Key key) =>
    tester.widget<Semantics>(find.byKey(key)).properties;

void main() {
  late _GroupApi api;

  setUp(() {
    api = _GroupApi();
    addTearDown(LunaRustBridge.useMockMemoryApi(api));
    final library = LunaRustBridge.personaLibrary.value;
    final appearance = LunaRustBridge.appearanceConfig.value;
    LunaRustBridge.appearanceConfig.value = lunaDefaultAppearance;
    addTearDown(() {
      LunaRustBridge.personaLibrary.value = library;
      LunaRustBridge.appearanceConfig.value = appearance;
    });
  });

  testWidgets('proactive summary tracks group-only, mixed and deleted groups', (
    tester,
  ) async {
    final roles = LunaRustBridge.proactiveConfigs;
    final oldRoles = roles.value;
    final oldGroups = LunaGroupBridge.enabledProactiveGroups.value;
    addTearDown(() {
      roles.value = oldRoles;
      LunaGroupBridge.enabledProactiveGroups.value = oldGroups;
    });
    roles.value = const [];
    final now = DateTime.now();
    LunaGroupBridge.enabledProactiveGroups.value = null;
    await _open<void>(
      tester,
      const SettingsScreen(embeddedInTab: true),
      (_) {},
    );
    expect(find.text('已开启 1 个'), findsOneWidget);
    await LunaGroupBridge.setProactiveEnabled(_groupId, false, now);
    await tester.pump();
    expect(find.text('已关闭'), findsOneWidget);
    roles.value = const [
      LunaProactiveRoleConfig(cardId: 'role_1', enabled: true),
    ];
    await LunaGroupBridge.setProactiveEnabled(_groupId, true, now);
    await tester.pump();
    expect(find.text('已开启 2 个'), findsOneWidget);
    final storage = Directory.systemTemp.createTempSync(
      'luna_proactive_group_',
    );
    LunaChatStorage.storageDirOverride = storage.path;
    addTearDown(() async {
      LunaChatStorage.resetForTest();
      await storage.delete(recursive: true);
    });
    await tester.runAsync(() => LunaGroupBridge.delete(_groupId));
    await tester.pump();
    expect(find.text('已开启 1 个'), findsOneWidget);
  });

  testWidgets('group search only shows an empty result after a query', (
    tester,
  ) async {
    await _open<String>(
      tester,
      LunaGroupSearchScreen(details: api.current),
      (_) {},
    );
    final input = find.byKey(LunaGroupSearchScreen.inputKey);
    await tester.enterText(input, '没有的词');
    await tester.pump(const Duration(milliseconds: 100));
    expect(find.text('没有找到消息'), findsNothing);
    await tester.pump(const Duration(milliseconds: 100));
    await tester.pumpAndSettle();
    expect(find.text('没有找到消息'), findsOneWidget);
    await tester.enterText(input, ' ');
    await tester.pumpAndSettle();
    expect(find.text('查找聊天记录'), findsOneWidget);
  });

  testWidgets('one role can add another without losing the group draft', (
    tester,
  ) async {
    _enableRoles(1);
    await _open<GroupDetailsDto>(
      tester,
      const LunaGroupEditorScreen.create(),
      (_) {},
    );
    await tester.enterText(find.byKey(LunaGroupEditorScreen.nameKey), '喝茶');
    expect(find.text('添加角色'), findsOneWidget);
    _enableRoles(2);
    await tester.pumpAndSettle();
    expect(find.text('添加角色'), findsNothing);
    expect(find.text('喝茶'), findsOneWidget);
  });

  testWidgets(
    'group picker enforces 2 to 10 roles and uses the active accent',
    (tester) async {
      _enableRoles(11);
      GroupDetailsDto? created;
      await _open<GroupDetailsDto>(
        tester,
        const LunaGroupEditorScreen.create(),
        (group) => created = group,
      );
      expect(
        _semantics(tester, LunaGroupEditorScreen.confirmKey).enabled,
        isFalse,
      );
      await tester.tap(find.byKey(LunaGroupEditorScreen.roleKey('role_2')));
      await tester.pumpAndSettle();
      expect(
        _semantics(tester, LunaGroupEditorScreen.confirmKey).enabled,
        isFalse,
      );
      await tester.tap(find.byKey(LunaGroupEditorScreen.roleKey('role_1')));
      await tester.pumpAndSettle();
      expect(
        _semantics(tester, LunaGroupEditorScreen.confirmKey).enabled,
        isTrue,
      );
      final selection = tester.widget<AnimatedContainer>(
        find.byKey(const ValueKey('luna_group_selection_role_1')),
      );
      expect((selection.decoration! as BoxDecoration).color, _accent);

      for (var index = 3; index <= 11; index++) {
        await tester.tap(
          find.byKey(LunaGroupEditorScreen.roleKey('role_$index')),
        );
        await tester.pumpAndSettle();
      }
      expect(
        _semantics(tester, LunaGroupEditorScreen.roleKey('role_11')).selected,
        isFalse,
      );
      expect(find.text('群聊最多 10 人'), findsOneWidget);
      await tester.enterText(
        find.byKey(LunaGroupEditorScreen.announcementKey),
        '今天聊晚饭',
      );
      await tester.tap(find.byKey(LunaGroupEditorScreen.confirmKey));
      await tester.pumpAndSettle();
      expect(created!.group.name, '角色2、角色1、角色3');
      expect(created!.group.announcement, '今天聊晚饭');
      expect(api.createdMembers, hasLength(10));
      expect(api.createdMembers!.first.roleSummary, '角色定位2');
    },
  );

  testWidgets('group details applies edits and keeps at least two members', (
    tester,
  ) async {
    _enableRoles(3);
    final storage = Directory.systemTemp.createTempSync('luna_g5a_details_');
    LunaChatStorage.storageDirOverride = storage.path;
    final groups = LunaGroupChats(LunaComposerDrafts())
      ..updateDetails(api.current);
    addTearDown(() async {
      groups.dispose();
      LunaChatStorage.resetForTest();
      await storage.delete(recursive: true);
    });
    bool? deleted;
    await _open<bool>(
      tester,
      LunaGroupDetailsScreen(details: api.current, groups: groups),
      (result) => deleted = result,
    );
    expect(find.byKey(LunaGroupDetailsScreen.removeKey), findsNothing);
    await tester.tap(find.byKey(LunaGroupDetailsScreen.addKey));
    await tester.pumpAndSettle();
    expect(find.text('角色1'), findsNothing);
    await tester.tap(find.byKey(LunaGroupEditorScreen.roleKey('role_3')));
    await tester.pump();
    await tester.tap(find.byKey(LunaGroupEditorScreen.confirmKey));
    await tester.pumpAndSettle();
    expect(groups.detailsFor(_groupId)!.members, hasLength(3));
    expect(find.text('角色3'), findsOneWidget);
    expect(find.byKey(LunaGroupDetailsScreen.addKey), findsNothing);

    await tester.tap(find.byKey(LunaGroupDetailsScreen.removeKey));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(LunaGroupEditorScreen.roleKey('role_3')));
    await tester.pump();
    await tester.tap(find.byKey(LunaGroupEditorScreen.roleKey('role_2')));
    await tester.pumpAndSettle();
    expect(
      _semantics(tester, LunaGroupEditorScreen.roleKey('role_2')).selected,
      isFalse,
    );
    await tester.tap(find.byKey(LunaGroupEditorScreen.confirmKey));
    await tester.pumpAndSettle();
    expect(groups.detailsFor(_groupId)!.members, hasLength(2));
    expect(api.removed, ['role_3']);

    for (final (key, text) in [
      (LunaGroupDetailsScreen.nameKey, '夜间闲聊'),
      (LunaGroupDetailsScreen.announcementKey, '周末早一点出门'),
      (LunaGroupDetailsScreen.nicknameKey, '秋禾'),
    ]) {
      await tester.tap(find.byKey(key));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(LunaGroupDetailsScreen.editFieldKey),
        text,
      );
      await tester.pump();
      await tester.tap(find.byKey(LunaGroupDetailsScreen.dialogConfirmKey));
      await tester.pumpAndSettle();
      expect(find.text(text), findsOneWidget);
    }
    expect(groups.detailsFor(_groupId)!.group.name, '夜间闲聊');
    expect(groups.detailsFor(_groupId)!.group.announcement, '周末早一点出门');
    expect(groups.detailsFor(_groupId)!.effectiveUserName, '秋禾');
    final pin = find.byType(LunaGlassSwitch);
    await tester.ensureVisible(pin);
    await tester.tap(pin);
    await pumpUntilIo(tester, () => groups.isPinned(_groupId));
    expect(groups.entries.single.isPinned, isTrue);

    final clear = find.byKey(LunaGroupDetailsScreen.clearKey);
    final confirm = find.byKey(LunaGroupDetailsScreen.dialogConfirmKey);
    await tester.ensureVisible(clear);
    await tester.tap(clear);
    await tester.pumpAndSettle();
    expect(find.text('清空群记录？'), findsOneWidget);
    await tester.tap(find.text('取消'));
    await tester.pumpAndSettle();
    expect(api.actions, isEmpty);
    await tester.tap(clear);
    await tester.pumpAndSettle();
    await tester.tap(confirm);
    await tester.pumpAndSettle();
    await pumpUntilIo(tester, () => api.actions.isNotEmpty);
    await tester.pumpAndSettle();
    expect(api.actions, ['clear:$_groupId']);

    final delete = find.byKey(LunaGroupDetailsScreen.deleteKey);
    await tester.ensureVisible(delete);
    await tester.tap(delete);
    await tester.pumpAndSettle();
    expect(find.text('删除并退出群聊？'), findsOneWidget);
    await tester.tap(confirm);
    await tester.pumpAndSettle();
    await pumpUntilIo(tester, () => deleted != null);
    await tester.pumpAndSettle();
    expect(api.actions, ['clear:$_groupId', 'delete:$_groupId']);
    expect(deleted, isTrue);
  });

  testWidgets(
    'group avatar centers two to nine rounded tiles and caps at nine',
    (tester) async {
      _enableRoles(1);
      const avatarKey = Key('avatar_fixture');
      for (var count = 2; count <= 10; count++) {
        await tester.pumpWidget(
          MaterialApp(
            theme: buildLunaTheme(accentColor: _accent),
            home: Center(
              child: LunaBackdropStyle(
                solidColor: LunaColors.pureBlack,
                child: LunaGroupAvatar(
                  key: avatarKey,
                  size: 64,
                  members: [
                    for (var i = 1; i <= count; i++) _member('role_$i', '林$i'),
                  ],
                ),
              ),
            ),
          ),
        );
        final tiles = tester.widgetList<LunaCharacterAvatar>(
          find.descendant(
            of: find.byKey(avatarKey),
            matching: find.byType(LunaCharacterAvatar),
          ),
        );
        expect(tiles, hasLength(math.min(count, 9)));
        expect(tiles.last.avatarPath, isEmpty);
        expect(tiles.every((tile) => tile.cornerRadius != null), isTrue);
        expect(tiles.first.adaptiveMonogram, isFalse);
        expect(tiles.skip(1).every((tile) => tile.adaptiveMonogram), isTrue);
        expect(tester.takeException(), isNull);
      }
      await tester.pumpWidget(
        MaterialApp(
          theme: buildLunaTheme(accentColor: _accent),
          home: Center(
            child: LunaGroupAvatar(
              key: avatarKey,
              size: 64,
              members: [
                _member('role_1', '林'),
                _member('gone_1', '雾'),
                _member('gone_2', '月'),
              ],
            ),
          ),
        ),
      );
      final first = tester.getCenter(find.byKey(const ValueKey('role_1')));
      final second = tester.getCenter(find.byKey(const ValueKey('gone_1')));
      final third = tester.getCenter(find.byKey(const ValueKey('gone_2')));
      expect(first.dx, (second.dx + third.dx) / 2);
      expect(first.dy, lessThan(second.dy));
      expect(find.text('雾'), findsOneWidget);
      final avatarTile = find.byKey(const ValueKey('role_1'));
      expect(tester.widget<LunaCharacterAvatar>(avatarTile).displayName, '角色1');
      LunaRustBridge.personaLibrary.value = PersonaLibraryDto(
        activeCardId: 'role_1',
        cards: [_card(1, avatarPath: 'current-role-avatar.png')],
      );
      await tester.pump();
      expect(
        tester.widget<LunaCharacterAvatar>(avatarTile).avatarPath,
        'current-role-avatar.png',
      );
    },
  );
}
