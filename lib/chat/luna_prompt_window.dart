part of '../luna_chat_engine.dart';

typedef _LunaPromptWindow = ({
  List<LunaChatMessage> allMessages,
  List<LunaChatMessage> window,
  int startIdx,
  int absoluteStart,
  LunaHistoryPrefix? prefix,
});

extension _LunaPromptSelection on LunaChatEngine {
  Future<_LunaPromptWindow?> _preparePromptWindow(
    _LunaReplyTurn turn,
    String cardId,
    List<LunaChatMessage> allMessages,
    LunaHistoryPrefix? prefix,
  ) async {
    final conversationId = turn.conversationId;
    var retained = await _memoryPromptStart(
      conversationId,
      cardId,
      allMessages,
      prefix,
    );
    if (!_isCurrentReply(turn)) return null;
    // UI pagination must not truncate an otherwise valid model window. Read
    // just the missing pages, without publishing them to the feed.
    final budget = LunaRustBridge.textModelFor(cardId).value.contextLength;
    if (retained < 0 && prefix != null) {
      final pages = <List<LunaChatMessage>>[];
      var left = budget - _promptCost(allMessages);
      while (prefix != null && retained < 0 && left > 0) {
        final page = await LunaPrivateChatStorage.loadPage(
          conversationId,
          previous: prefix,
        );
        if (!_isCurrentReply(turn)) return null;
        final older = LunaChatStorage.messagesForMemory(page.messages);
        pages.add(older);
        prefix = page.prefix;
        retained += older.length;
        left -= _promptCost(older);
      }
      allMessages = [
        for (final page in pages.reversed) ...page,
        ...allMessages,
      ];
    }
    // Failed sends have memory positions but aren't part of the dialogue.
    final history = allMessages;
    retained = retained.clamp(0, history.length);
    if (history.any((m) => m.replyState == LunaReplyState.failed)) {
      retained -= history
          .take(retained)
          .where((m) => m.replyState == LunaReplyState.failed)
          .length;
      allMessages = history
          .where((m) => m.replyState != LunaReplyState.failed)
          .toList();
    }
    final startIdx = _dispatchStart(allMessages, retained, budget, turn);
    final window = startIdx == 0 ? allMessages : allMessages.sublist(startIdx);
    final absoluteStart =
        (prefix?.count ?? 0) +
        (identical(history, allMessages)
            ? startIdx
            : history.indexOf(window.first));
    return (
      allMessages: allMessages,
      window: window,
      startIdx: startIdx,
      absoluteStart: absoluteStart,
      prefix: prefix,
    );
  }

  int _messageCost(LunaChatMessage m) {
    if (m.isRecalled || m.replyState == LunaReplyState.failed) return 0;
    final imageCost = m.isUser ? m.visualAttachmentCount * 768 : 0;
    if (m.text.isEmpty && imageCost == 0) return 0;
    return 12 + (m.text.length ~/ 2) + imageCost;
  }

  int _promptCost(List<LunaChatMessage> rows) =>
      rows.fold(0, (sum, m) => sum + _messageCost(m));

  // Skip history that cannot possibly fit before resolving photos, quotes and
  // sticker labels. Rust computes the final budget per request, including search.
  int _dispatchStart(
    List<LunaChatMessage> messages,
    int retained,
    int left,
    _LunaReplyTurn turn,
  ) {
    final anchor = turn.followup == null
        ? messages.indexWhere((m) => m.replyTurnId == turn.id)
        : messages.lastIndexWhere((m) => m.isUser && !m.isRecalled);
    // A recovered detached reply can be the first visible turn. Its delivered
    // assistant bubbles are the anchor; there is no user text to synthesize.
    if (anchor < 0) {
      if (turn.followup != null &&
          messages.isNotEmpty &&
          !messages.last.isUser) {
        return 0;
      }
      throw const _LunaReplyFailure(LunaEvent.chatUnavailable);
    }
    var floor = math.min(retained, anchor);
    while (floor > 0 && messages[floor - 1].isUser && messages[floor].isUser) {
      floor--;
    }
    int? start;
    for (var i = messages.length - 1; i >= floor; i--) {
      final m = messages[i];
      left -= _messageCost(m);
      if (i <= anchor &&
          m.isUser &&
          !m.isRecalled &&
          (i == 0 || !messages[i - 1].isUser)) {
        if (left < 0) return start ?? i;
        start = i;
      }
    }
    return floor;
  }
}

// Only index targets referenced in the prompt, not the whole visible history.
Map<String, int> _quoteSourceIndices(_LunaPromptWindow prompt) {
  final pending = <String>{
    for (final message in prompt.window)
      if (!message.isRecalled) ?message.replyToMessageId,
  };
  final indices = <String, int>{};
  for (
    var i = prompt.allMessages.length - 1;
    i >= 0 && pending.isNotEmpty;
    i--
  ) {
    final id = prompt.allMessages[i].id;
    if (pending.remove(id)) indices[id] = i;
  }
  return indices;
}
