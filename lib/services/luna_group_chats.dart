import 'dart:async';
import 'dart:io' show File;
import 'dart:math';

import 'package:clock/clock.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show PlatformInt64, PlatformInt64Util;
import 'package:luna/services/luna_voice.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_background_bridge.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_sticker_library.dart';
import 'package:luna/services/luna_typing_rhythm.dart';
import 'package:luna/services/luna_user_profile.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/src/rust/api/chat_completion.dart' show ChatImageInput;
import 'package:luna/src/rust/api/reply_delivery.dart';
import 'package:luna/src/rust/api/stickers.dart';

part '../chat/luna_group_dispatch.dart';

typedef LunaGroupListEntry = ({
  GroupDetailsDto details,
  GroupMessageDto? latest,
  bool isPinned,
  bool hasUnread,
  bool hasUnreadMention,
});

typedef _GroupListSnapshot = (
  GroupDetailsDto,
  GroupMessageDto?,
  GroupUnreadDto,
);

class LunaGroupChats extends ChangeNotifier {
  LunaGroupChats(this.drafts) {
    LunaRustBridge.personaLibrary.addListener(_onPersonaLibrary);
    LunaUserProfile.nickname.addListener(_refreshRoster);
  }

  final LunaComposerDrafts drafts;
  late final _dispatch = _LunaGroupDispatch(this);
  final _groups = <String, GroupDetailsDto>{};
  final _latest = <String, GroupMessageDto>{};
  final _unread = <String, GroupUnreadDto>{};
  final _proactiveTyping = <String, String>{};
  final _proactiveReads = <String, Object>{};
  final _preferences = <String, LunaGroupListPreference>{};
  final _feeds = <String, List<LunaChatMessage>>{};
  final _ready = <String>{};
  final _submitting = <String>{};
  final _resetting = <String>{};
  final _checkedActivePlan = <String>{};
  final _lastPatAt = <String, int>{};
  final _random = Random.secure();
  var _rosterCards = LunaRustBridge.personaLibrary.value.cards;
  Future<void>? _preferencesLoad;
  String? _openGroup;
  ValueChanged<String>? _onImageFailure;
  String? _visibleGroup;
  String? _readableGroup;
  String? _entryUnreadMessage;
  String? _lastLocalSend;
  bool _disposed = false;
  int _listRevision = 0;

  Iterable<LunaGroupListEntry> get entries sync* {
    for (final details in _groups.values) {
      final id = details.group.groupId;
      final latest = _latest[id];
      final preference = _preference(id);
      yield (
        details: details,
        latest: latest,
        isPinned: preference.pinned,
        hasUnread: _unread[id]?.firstMessageId != null,
        hasUnreadMention: _unread[id]?.mentionsUser == true,
      );
    }
  }

  GroupDetailsDto? detailsFor(String id) => _groups[id];
  List<LunaChatMessage> messagesFor(String id) => _feeds[id] ?? const [];
  bool isReady(String id) => _ready.contains(id) && !_resetting.contains(id);
  bool get hasOpenGroup => _openGroup != null;
  String? lastLocalSendFor(String id) =>
      _openGroup == id ? _lastLocalSend : null;
  String? entryUnreadMessageFor(String id) =>
      _openGroup == id ? _entryUnreadMessage : null;

  String? typingTextFor(String id) {
    if (_dispatch.isActive(id)) return _dispatch.typingText(id);
    final name = _proactiveTyping[id];
    return name == null ? null : '$name 正在输入';
  }

  void noteComposerEdit(String id) => _dispatch.extendMergeWindow(id);
  void setForeground(bool foreground) => _dispatch.setForeground(foreground);

  @visibleForTesting
  int turnEpochFor(String id) => _dispatch.epochFor(id);

  Future<void> refresh() async {
    await _loadPreferences();
    final revision = ++_listRevision;
    final summaries = await LunaGroupBridge.list();
    final entries = await Future.wait([
      for (final summary in summaries)
        _fetchEntry(summary.groupId, _preference(summary.groupId).readThrough),
    ]);
    if (_disposed || revision != _listRevision) return;
    _groups
      ..clear()
      ..addEntries(
        entries.map((entry) => MapEntry(entry.$1.group.groupId, entry.$1)),
      );
    _latest.clear();
    _unread.clear();
    for (final (details, latest, unread) in entries) {
      final id = details.group.groupId;
      if (latest != null) _latest[id] = latest;
      if (unread.firstMessageId != null) _unread[id] = unread;
      if (_readableGroup == id && _visibleGroup == id) _markSeen(id);
    }
    _emit();
  }

  static Future<_GroupListSnapshot> _fetchEntry(
    String id,
    String? readThrough,
  ) async {
    final (details, latest, unread) = await (
      LunaGroupBridge.details(id),
      LunaGroupBridge.listMessages(id, limit: 1),
      LunaGroupBridge.unread(id, readThrough),
    ).wait;
    return (details, latest.lastOrNull, unread);
  }

  void updateDetails(GroupDetailsDto details) {
    _listRevision++;
    _groups[details.group.groupId] = details;
    _emit();
  }

  void _refreshRoster() {
    if (_groups.isNotEmpty) {
      runLunaDetached(_reloadDetails(), LunaEvent.storageFailed);
    }
  }

  void _onPersonaLibrary() {
    final cards = LunaRustBridge.personaLibrary.value.cards;
    if (listEquals(_rosterCards, cards)) return;
    _rosterCards = cards;
    _refreshRoster();
  }

  Future<void> _reloadDetails() async {
    final before = Map.of(_groups);
    final details = await Future.wait(before.keys.map(LunaGroupBridge.details));
    if (_disposed) return;
    for (final group in details) {
      final id = group.group.groupId;
      if (identical(_groups[id], before[id])) _groups[id] = group;
    }
    _emit();
  }

  Future<void> open(String id, {ValueChanged<String>? onImageFailure}) async {
    _lastLocalSend = null;
    _openGroup = id;
    _onImageFailure = onImageFailure;
    setVisible(id, true);
    if (_resetting.contains(id)) return;
    final epoch = _dispatch.epochFor(id);
    bool current() =>
        !_disposed &&
        _openGroup == id &&
        !_resetting.contains(id) &&
        _dispatch.epochFor(id) == epoch;
    await _loadPreferences();
    if (!current()) return;
    if (!_ready.contains(id)) {
      final cached = await LunaGroupBridge.loadCachedMessages(id);
      if (!current()) return;
      _feeds[id] = cached;
      _emit();
      final messages = await LunaGroupBridge.syncMessages(id);
      if (!current()) return;
      _feeds[id] = messages;
      _ready.add(id);
    }
    final messages = messagesFor(id);
    final readThrough = _preference(id).readThrough;
    final readIndex = messages.lastIndexWhere(
      (message) => message.id == readThrough,
    );
    _entryUnreadMessage = messages
        .skip(readIndex + 1)
        .where(
          (message) =>
              !message.isUser && !message.isRecalled && !message.isSystemEvent,
        )
        .firstOrNull
        ?.id;
    _readableGroup = id;
    if (_visibleGroup == id) _markSeen(id);
    _emit();
    if (_checkedActivePlan.add(id)) {
      runLunaDetached(_dispatch.resume(id, messages), LunaEvent.storageFailed);
    }
    if (LunaBackgroundBridge.isDetachedExecutionAvailable) {
      runLunaDetached(refreshProactiveTyping(id), LunaEvent.backgroundFailed);
    }
  }

  void close(String id) {
    if (_openGroup == id) {
      _openGroup = null;
      _onImageFailure = null;
      _entryUnreadMessage = null;
    }
    if (_readableGroup == id) _readableGroup = null;
    setVisible(id, false);
    _interruptProactiveTyping(id);
    _observeMemory(id, flush: true);
    _releaseFeed(id);
    _emit();
  }

  void _observeMemory(String id, {required bool flush}) {
    if (_disposed || _resetting.contains(id)) return;
    runLunaDetached(
      LunaGroupBridge.observeMemory(id, flush: flush),
      LunaEvent.groupMemoryObserveFailed,
    );
  }

  void _releaseFeed(String id) {
    if (_openGroup == id ||
        _dispatch.isActive(id) ||
        _submitting.contains(id)) {
      return;
    }
    _feeds.remove(id);
    _ready.remove(id);
    _checkedActivePlan.remove(id);
  }

  void setVisible(String id, bool visible) {
    if (!visible) {
      if (_visibleGroup == id) {
        _visibleGroup = null;
        runLunaDetached(
          LunaBackgroundBridge.setActiveForegroundGroup(null),
          LunaEvent.backgroundFailed,
        );
      }
      return;
    }
    if (_visibleGroup == id) return;
    _visibleGroup = id;
    runLunaDetached(
      LunaBackgroundBridge.setActiveForegroundGroup(id),
      LunaEvent.backgroundFailed,
    );
    if (_readableGroup == id && _markSeen(id)) _emit();
    if (LunaBackgroundBridge.isDetachedExecutionAvailable) {
      runLunaDetached(_recordProactiveVisit(id), LunaEvent.backgroundFailed);
    }
  }

  bool _markSeen(String id) {
    final row = _latest[id];
    final tail = _feeds[id]?.lastOrNull;
    final latest = (tail?.groupPosition ?? 0) > (row?.position.toInt() ?? 0)
        ? tail!.id
        : row?.messageId;
    final previous = _preference(id);
    final cleared = _unread.remove(id) != null;
    if (latest == null || previous.readThrough == latest) {
      if (cleared) _listRevision++;
      return cleared;
    }
    _listRevision++;
    _preferences[id] = (pinned: previous.pinned, readThrough: latest);
    unawaited(_savePreferences());
    return true;
  }

  Future<void> _recordProactiveVisit(String id) async {
    final read = _proactiveReads[id] = Object();
    final state = await LunaGroupBridge.recordProactiveActivity(
      id,
      clock.now(),
    );
    _showProactiveTyping(id, read, state.typingName);
    if (state.enabled) {
      await LunaBackgroundBridge.syncGroupProactiveSchedule(id);
    }
  }

  Future<void> refreshProactiveTyping(String id) async {
    if (_disposed || _openGroup != id || _resetting.contains(id)) return;
    final read = _proactiveReads[id] = Object();
    final state = await LunaGroupBridge.proactiveConfig(id, clock.now());
    _showProactiveTyping(id, read, state.typingName);
  }

  void _showProactiveTyping(String id, Object read, String? name) {
    if (_disposed || !identical(_proactiveReads[id], read)) return;
    _proactiveReads.remove(id);
    if (_openGroup != id || _submitting.contains(id)) {
      return;
    }
    if (name == _proactiveTyping[id]) return;
    if (name == null) {
      _proactiveTyping.remove(id);
    } else {
      _proactiveTyping[id] = name;
    }
    _emit();
  }

  void _interruptProactiveTyping(String id) {
    _proactiveReads.remove(id);
    if (_proactiveTyping.remove(id) != null) _emit();
  }

  void _syncProactiveSchedule(String id, {bool clearNotification = false}) {
    if (!LunaBackgroundBridge.isDetachedExecutionAvailable) return;
    if (clearNotification) {
      runLunaDetached(
        LunaBackgroundBridge.clearGroupNotification(id),
        LunaEvent.backgroundFailed,
      );
    }
    runLunaDetached(
      LunaBackgroundBridge.syncGroupProactiveSchedule(id),
      LunaEvent.backgroundFailed,
    );
  }

  Future<void> togglePin(String id) async {
    await _loadPreferences();
    await setPinned(id, !isPinned(id));
  }

  bool isPinned(String id) => _preference(id).pinned;

  Future<void> setPinned(String id, bool pinned) async {
    await _loadPreferences();
    final previous = _preference(id);
    if (previous.pinned == pinned) return;
    _preferences[id] = (pinned: pinned, readThrough: previous.readThrough);
    _emit();
    await _savePreferences();
  }

  Future<GroupDetailsDto> setUserNickname(String id, String nickname) async {
    final next = await LunaGroupBridge.setUserNickname(id, nickname);
    updateDetails(next);
    return next;
  }

  Future<GroupDetailsDto> editGroup(
    String id, {
    required String name,
    required String announcement,
  }) => _mutateGroup(
    id,
    () => LunaGroupBridge.updateWithEvent(
      id,
      name: name,
      announcement: announcement,
      localOffsetMinutes: _offsetMinutes,
    ),
    advancesTurn: true,
  );

  Future<GroupDetailsDto> inviteMembers(
    String id,
    List<GroupMemberInput> members,
  ) => _mutateGroup(
    id,
    () => LunaGroupBridge.addMembersWithEvent(
      id,
      members,
      localOffsetMinutes: _offsetMinutes,
    ),
    advancesTurn: true,
  );

  Future<GroupDetailsDto> removeMembers(String id, List<String> cardIds) =>
      _mutateGroup(
        id,
        () => LunaGroupBridge.removeMembersWithEvent(
          id,
          cardIds,
          localOffsetMinutes: _offsetMinutes,
        ),
      );

  int get _offsetMinutes => clock.now().timeZoneOffset.inMinutes;

  Future<GroupDetailsDto> _mutateGroup(
    String id,
    Future<GroupMutationDto> Function() mutate, {
    bool advancesTurn = false,
  }) async {
    late GroupDetailsDto details;
    await _commitEvent(id, () async {
      final result = await mutate();
      details = result.details;
      if (!_disposed && !_resetting.contains(id)) updateDetails(details);
      return result.event;
    }, advancesTurn: advancesTurn);
    return details;
  }

  Future<void>? pat(String id, String cardId) {
    if (!isReady(id) || _submitting.contains(id)) return null;
    final now = clock.now().millisecondsSinceEpoch;
    final last = _lastPatAt[id];
    if (last != null && now - last < 5000) return null;
    _lastPatAt[id] = now;
    return _commitEvent(
      id,
      () => LunaGroupBridge.patMember(
        id,
        cardId,
        localOffsetMinutes: _offsetMinutes,
      ),
      advancesTurn: true,
    );
  }

  Future<void> _commitEvent(
    String id,
    Future<GroupMessageDto?> Function() write, {
    required bool advancesTurn,
  }) async {
    if (_disposed || _resetting.contains(id) || !_submitting.add(id)) {
      throw StateError('群聊暂不可用');
    }
    final turn = advancesTurn ? _dispatch.begin(id, mergeUser: false) : null;
    if (advancesTurn) _interruptProactiveTyping(id);
    try {
      final row = await write();
      if (_disposed || _resetting.contains(id)) return;
      if (row != null) {
        _syncProactiveSchedule(id);
        final message = LunaGroupBridge.toChatMessage(row);
        _publish(id, row, [message]);
        if (turn != null && _dispatch.current(turn)) {
          _dispatch.accept(turn, message);
        } else {
          await LunaGroupBridge.saveSnapshot(
            id,
            () => _resetting.contains(id) ? null : messagesFor(id),
          );
        }
      } else if (turn != null) {
        _dispatch.reject(turn);
      }
    } catch (_) {
      if (turn != null) _dispatch.reject(turn);
      rethrow;
    } finally {
      _submitting.remove(id);
      _releaseFeed(id);
    }
  }

  Future<void> clear(String id) async {
    if (!_beginReset(id)) return;
    try {
      await LunaGroupBridge.clearHistory(id);
      _syncProactiveSchedule(id, clearNotification: true);
      _reset(id);
      final scope = LunaComposerDrafts.groupScope(id);
      if (drafts[scope] case final draft?) {
        drafts.update(
          scope,
          text: draft.text,
          quoteId: null,
          photos: draft.photos,
          mentions: draft.mentions,
        );
        await drafts.flush();
      }
    } finally {
      _resetting.remove(id);
      _emit();
    }
  }

  Future<void> delete(String id) async {
    if (!_beginReset(id)) return;
    try {
      await LunaGroupBridge.delete(id);
      _syncProactiveSchedule(id, clearNotification: true);
      _reset(id);
      _ready.remove(id);
      _groups.remove(id);
      _preferences.remove(id);
      _lastPatAt.remove(id);
      _checkedActivePlan.remove(id);
      _dispatch.forget(id);
      await drafts.forgetGroup(id);
      await _savePreferences();
    } finally {
      _resetting.remove(id);
      _emit();
    }
  }

  bool _beginReset(String id) {
    if (!_resetting.add(id)) return false;
    _listRevision++;
    _dispatch.interrupt(id);
    _interruptProactiveTyping(id);
    _emit();
    return true;
  }

  void _reset(String id) {
    _listRevision++;
    _latest.remove(id);
    _unread.remove(id);
    if (_openGroup == id) _entryUnreadMessage = null;
    final previous = _preference(id);
    _preferences[id] = (pinned: previous.pinned, readThrough: null);
    unawaited(_savePreferences());
    if (_openGroup == id) {
      _feeds[id] = const [];
      _ready.add(id);
    }
    _releaseFeed(id);
  }

  Future<bool> send(
    String id,
    LunaOutgoingMessage outgoing, {
    List<String> mentionedCardIds = const [],
    bool isMentionAll = false,
    StickerDto? sticker,
    Uint8List? voice,
  }) async {
    if (_disposed || !isReady(id) || !_submitting.add(id)) return false;
    final turn = _dispatch.begin(id);
    _interruptProactiveTyping(id);
    final now = clock.now();
    final messageId =
        'gmsg_${now.microsecondsSinceEpoch}_${_random.nextInt(1 << 32)}';
    GroupUserMessageInput input(StickerMediaDto? media) =>
        GroupUserMessageInput(
          messageId: messageId,
          senderName: detailsFor(id)?.effectiveUserName ?? '你',
          content: outgoing.text,
          mentionedCardIds: mentionedCardIds,
          isMentionAll: isMentionAll,
          sticker: media,
          photoCount: outgoing.photos.length,
          replyToMessageId: outgoing.replyToMessageId,
          localOffsetMinutes: now.timeZoneOffset.inMinutes,
        );
    Future<({GroupMessageDto row, LunaChatMessage message})?> append(
      StickerMediaDto? media,
    ) async {
      if (!_dispatch.current(turn)) return null;
      return LunaGroupBridge.appendMessage(
        id,
        input(media),
        outgoing.photos,
        voice: voice,
      );
    }

    try {
      final submitted = await (sticker == null
          ? append(null)
          : LunaStickerLibrary.user.withMedia(sticker, append));
      if (submitted == null) return false;
      _syncProactiveSchedule(id);
      if (!_dispatch.current(turn)) return true;
      if (_openGroup == id) _lastLocalSend = submitted.message.id;
      _publish(id, submitted.row, [submitted.message]);
      _dispatch.accept(turn, submitted.message);
      return true;
    } catch (_) {
      _dispatch.reject(turn);
      rethrow;
    } finally {
      _submitting.remove(id);
      _releaseFeed(id);
    }
  }

  Future<void> consumeProactiveMessages(
    String id,
    Set<String> messageIds,
  ) async {
    if (_disposed || messageIds.isEmpty) return;
    await _loadPreferences();
    await LunaGroupBridge.mergeBackgroundMessages(id, messageIds, (
      rows,
      added,
    ) async {
      if (_disposed || _resetting.contains(id)) return;
      final details = _groups[id] ?? await LunaGroupBridge.details(id);
      if (_disposed || _resetting.contains(id)) return;
      final unread = await LunaGroupBridge.unread(
        id,
        _preference(id).readThrough,
      );
      if (_disposed || _resetting.contains(id)) return;
      _groups.putIfAbsent(id, () => details);
      final known = _latest[id];
      final latest = known == null
          ? (await LunaGroupBridge.listMessages(id, limit: 1)).lastOrNull
          : rows.fold(
              known,
              (a, b) => a.position.toInt() > b.position.toInt() ? a : b,
            );
      if (_disposed || _resetting.contains(id)) return;
      if (latest == null) return;
      _publish(id, latest, added, unread: unread);
      if (_dispatch._foreground &&
          _visibleGroup == id &&
          LunaBackgroundBridge.isDetachedExecutionAvailable) {
        runLunaDetached(_recordProactiveVisit(id), LunaEvent.backgroundFailed);
      }
      _releaseFeed(id);
    });
  }

  void _publish(
    String id,
    GroupMessageDto latest,
    List<LunaChatMessage> added, {
    GroupUnreadDto? unread,
  }) {
    final before = messagesFor(id);
    final byId = {for (final message in added) message.id: message};
    final merged = [
      for (final message in before) byId.remove(message.id) ?? message,
      ...byId.values,
    ];
    if (byId.isNotEmpty &&
        (byId.values.first.groupPosition ?? 0) <
            (before.lastOrNull?.groupPosition ?? 0)) {
      merged.sort(
        (a, b) => (a.groupPosition ?? 0).compareTo(b.groupPosition ?? 0),
      );
    }
    _feeds[id] = List.unmodifiable(merged);
    if (_dispatch._foreground &&
        _visibleGroup == id &&
        byId.values.any(
          (message) => message.mentionsUser && !message.isRecalled,
        )) {
      unawaited(HapticFeedback.lightImpact());
    }
    if (latest.position.toInt() >= (_latest[id]?.position.toInt() ?? 0)) {
      _listRevision++;
      _latest[id] = latest;
    }
    if (_dispatch._foreground && _visibleGroup == id && _readableGroup == id) {
      _markSeen(id);
    } else if (unread != null) {
      if (unread.firstMessageId == null) {
        _unread.remove(id);
      } else {
        _unread[id] = unread;
      }
      _listRevision++;
    } else {
      final seenId = _preference(id).readThrough;
      final seenPosition = merged
          .where((message) => message.id == seenId)
          .firstOrNull
          ?.groupPosition;
      final newlyUnread = byId.values.where(
        (message) =>
            !message.isUser &&
            !message.isRecalled &&
            !message.isSystemEvent &&
            message.id != seenId &&
            (seenPosition == null ||
                (message.groupPosition ?? 0) > seenPosition),
      );
      if (newlyUnread.isNotEmpty) {
        final previous = _unread[id];
        _unread[id] = GroupUnreadDto(
          firstMessageId: previous?.firstMessageId ?? newlyUnread.first.id,
          mentionsUser:
              previous?.mentionsUser == true ||
              newlyUnread.any((message) => message.mentionsUser),
        );
        _listRevision++;
      }
    }
    _emit();
  }

  LunaGroupListPreference _preference(String id) =>
      _preferences[id] ?? (pinned: false, readThrough: null);

  Future<void> _loadPreferences() => _preferencesLoad ??= () async {
    try {
      _preferences.addAll(await LunaChatStorage.loadGroupListPreferences());
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
    }
  }();

  Future<void> _savePreferences() async {
    try {
      await LunaChatStorage.saveGroupListPreferences(_preferences);
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
    }
  }

  void _emit() {
    if (!_disposed) notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    LunaRustBridge.personaLibrary.removeListener(_onPersonaLibrary);
    LunaUserProfile.nickname.removeListener(_refreshRoster);
    _dispatch.dispose();
    super.dispose();
  }
}
