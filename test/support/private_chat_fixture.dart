import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show PlatformInt64, PlatformInt64Util;
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/src/rust/api/private_chat.dart';
import 'package:luna/models/luna_chat_models.dart' show LunaChatMessage, LunaConversationSummary;

final _fixtures = <String, PrivateChatFixture>{};
PrivateChatFixture privateChatFixture(String root) =>
    _fixtures.putIfAbsent(root, PrivateChatFixture.new);
void resetPrivateChatFixtures() => _fixtures.clear();

/// Widget tests exercise the real Dart write queue and DTO mappings with this
/// test double. Migration, constraints and I/O are covered by Rust and Android.
class PrivateChatFixture extends Fake implements PrivateChatDatabase {
  final conversations = <String, PrivateChatConversationDto>{};
  final messages = <String, List<PrivateChatMessageDto>>{};
  final drafts = <String, PrivateChatDraftDto>{};
  final composer = <String, PrivateChatComposerDraftDto>{};
  final commits = <PrivateChatBatchDto>[];
  final pageReads = <String>[];
  PrivateChatStateDto state = LunaPrivateChatStorage.stateDto(null, 0, 0);
  String? readError;
  Future<void> Function(PrivateChatBatchDto)? beforeCommit;
  Future<void> Function(String)? beforePage;

  @override
  Future<PrivateChatCatalogDto> catalog() async {
    if (readError case final error?) throw error;
    return PrivateChatCatalogDto(
      conversations: [
        for (final chat in conversations.values)
          PrivateChatHeadDto(
            conversation: chat,
            latest: messages[chat.id]?.lastWhereOrNull((m) => !m.replyDeferred),
            lastAtMs: messages[chat.id]
                ?.lastWhereOrNull(
                  (m) => !m.replyDeferred && (m.sentAtMs?.toInt() ?? 0) > 0,
                )
                ?.sentAtMs,
            hasDeferredReply: () {
              final rows = messages[chat.id];
              if (rows == null || rows.isEmpty) return false;
              if (rows.any((m) => m.replyDeferred)) return true;
              final tailStart = rows.length > 192 ? rows.length - 192 : 0;
              for (var i = tailStart; i < rows.length; i++) {
                final m = rows[i];
                if (m.sender == PrivateChatSender.ai && m.replyTurnId != null) {
                  return true;
                }
              }
              return false;
            }(),
          ),
      ],
      state: state,
      sentDrafts: drafts.values.toList(),
    );
  }

  @override
  Future<PrivateChatPageDto> page({
    required String conversationId,
    PlatformInt64? before,
    required int limit,
  }) async {
    pageReads.add(conversationId);
    if (beforePage case final load?) await load(conversationId);
    final rows = messages[conversationId] ?? const [];
    final end = before?.toInt() ?? rows.length;
    final start = (end - limit).clamp(0, end);
    return PrivateChatPageDto(
      messages: rows.sublist(start, end),
      nextBefore: start > 0 ? PlatformInt64Util.from(start) : null,
    );
  }

  @override
  Future<PrivateChatPrefixDto> historyPrefix({
    required String conversationId,
    required PlatformInt64 before,
  }) async {
    final earlier = messages[conversationId]!
        .take(before.toInt())
        .where(
          (row) =>
              row.id != row.callId &&
              (row.sender == PrivateChatSender.user || row.replyTurnId == null),
        );
    return PrivateChatPrefixDto(
      indexedRows: earlier.length,
      recalledIds: [
        for (final m in earlier)
          if (m.recall != null) m.id,
      ],
    );
  }

  @override
  Future<List<PrivateChatMessageDto>> quoteSources({
    required String conversationId,
    required List<String> ids,
    required PlatformInt64 before,
  }) async => messages[conversationId]!
      .take(before.toInt())
      .where((m) => ids.contains(m.id) && !m.replyDeferred)
      .toList();

  @override
  Future<bool> hasQuote({
    required String conversationId,
    required String id,
  }) async =>
      messages[conversationId]?.any(
        (row) => row.id == id && row.recall == null && !row.replyDeferred,
      ) ??
      false;

  @override
  Future<List<PrivateChatComposerDraftDto>> composerDrafts() async =>
      composer.values.toList();

  @override
  Future<void> saveComposerDrafts({
    required List<PrivateChatComposerDraftDto> drafts,
    required List<String> deletedScopes,
  }) async {
    for (final scope in deletedScopes) {
      composer.remove(scope);
    }
    for (final row in drafts) {
      composer[row.scope] = row;
    }
  }

  @override
  Future<void> commit({required PrivateChatBatchDto batch}) async {
    if (beforeCommit case final check?) await check(batch);
    for (final id in batch.deletedIds) {
      conversations.remove(id);
      messages.remove(id);
    }
    for (final chat in batch.conversations) {
      if (conversations.containsKey(chat.id)) {
        conversations[chat.id] = chat;
      } else {
        final previous = Map.of(conversations);
        conversations
          ..clear()
          ..[chat.id] = chat
          ..addAll(previous);
      }
    }
    for (final edit in batch.edits) {
      final rows = messages.putIfAbsent(edit.conversationId, () => []);
      for (final id in edit.removedIds) {
        rows.removeWhere((row) => row.id == id);
      }
      for (final row in edit.updates) {
        rows[rows.indexWhere((old) => old.id == row.id)] = row;
      }
      for (final run in edit.insertions) {
        final previous = run.afterId == null
            ? -1
            : rows.indexWhere((row) => row.id == run.afterId);
        rows.insertAll(previous + 1, run.messages);
      }
    }
    if (batch.state case final next?) state = next;
    for (final draft in batch.drafts) {
      if (draft.revision == null) {
        drafts.remove(draft.scope);
      } else {
        drafts[draft.scope] = draft;
      }
    }
    commits.add(batch);
  }
}

extension on List<PrivateChatMessageDto> {
  PrivateChatMessageDto? lastWhereOrNull(
    bool Function(PrivateChatMessageDto) test,
  ) {
    for (final row in reversed) {
      if (test(row)) return row;
    }
    return null;
  }
}

Future<LunaChatHistorySnapshot?> readPrivateHistory() async {
  await LunaChatStorage.flushPending();
  final catalog = await LunaPrivateChatStorage.loadCatalog();
  if (catalog == null) return null;
  final history = catalog.history;
  return LunaChatHistorySnapshot(
    conversations: history.conversations,
    messagesByConversation: {
      for (final chat in history.conversations)
        chat.id: await LunaPrivateChatStorage.loadMessages(chat.id),
    },
    activeConversationId: history.activeConversationId,
    conversationSeq: history.conversationSeq,
    messageSeq: history.messageSeq,
    messageIdsNormalized: true,
    sentComposerDrafts: history.sentComposerDrafts,
  );
}

Future<bool> seedPrivateHistory(LunaChatHistorySnapshot history) async {
  final current = await readPrivateHistory();
  final ids = {for (final chat in history.conversations) chat.id};
  return LunaPrivateChatStorage.commit(
    PrivateChatBatchDto(
      conversations: [
        for (final chat in history.conversations.reversed)
          if (!chat.isGroup) LunaPrivateChatStorage.conversationDto(chat),
      ],
      deletedIds: [
        for (final chat in current?.conversations ?? const <LunaConversationSummary>[])
          if (!ids.contains(chat.id)) chat.id,
      ],
      edits: [
        for (final MapEntry(:key, :value)
            in history.messagesByConversation.entries)
          ?LunaPrivateChatStorage.messageEdit(
            key,
            current?.messagesByConversation[key] ?? const <LunaChatMessage>[],
            value,
          ),
      ],
      state: LunaPrivateChatStorage.stateDto(
        history.activeConversationId,
        history.conversationSeq,
        history.messageSeq,
      ),
      drafts: [
        for (final MapEntry(key: scope, value: revision)
            in history.sentComposerDrafts.entries)
          PrivateChatDraftDto(
            scope: scope,
            revision: PlatformInt64Util.from(revision),
          ),
      ],
    ),
  );
}
