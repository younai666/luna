/// Client-side defense-in-depth sanitizer for hidden Luna directives and
/// legacy fake media placeholders.
///
/// Rust already parses and strips silent directives (`[[PACE:...]]`, `[[REACT:...]]`,
/// `[[STATUS:...]]`, `[[WEB_SEARCH:...]]`, `[[GEN_IMAGE:...]]`,
/// `[[GEN_GIF:...]]`) with broad format tolerance. This utility guarantees
/// that:
/// 1. No malformed/partial directive or `[用户发送了一张图片]` placeholder can
///    ever leak into a rendered chat bubble.
/// 2. Persisted dirty history from earlier versions is purified before being
///    sent back to the LLM, compacted, or ingested into character memory.
class LunaDirectiveSanitizer {
  const LunaDirectiveSanitizer._();

  static final RegExp _closedDirectiveRegex = RegExp(
    r'`?[\[【]{1,2}\s*(?:GEN[_ ]IMAGE|GEN[_ ]GIF|WEB[_ ]SEARCH|STATUS)\s*(?:[:：]|(?=\{))[\s\S]*?[\]】]{1,2}`?',
    caseSensitive: false,
  );

  static final RegExp _unclosedGenDirectiveRegex = RegExp(
    r'`?[\[【]{1,2}\s*(?:GEN[_ ]IMAGE|GEN[_ ]GIF)\s*(?:[:：]|(?=\{))[\s\S]*$',
    caseSensitive: false,
  );

  static final RegExp _unclosedSingleLineDirectiveRegex = RegExp(
    r'`?[\[【]{1,2}\s*(?:WEB[_ ]SEARCH|STATUS)\s*[:：][^\n]*',
    caseSensitive: false,
  );

  static final RegExp _timeDirectiveRegex = RegExp(
    r'`?[\[【［]+[ \t]*(?:LOCAL_TIME|CHAT_TIME)[ \t]*[:：][^\r\n\[\]【】［］]*[\]】］]{0,2}`?',
    caseSensitive: false,
  );

  static final RegExp _replyQuoteDirectiveRegex = RegExp(
    r'`?[\[【［]+[ \t]*REPLY_QUOTE[ \t]*[:：](?:[ \t]*\{(?:"(?:\\.|[^"\\\r\n])*"|[^"{}\r\n])*\}[ \t]*[\]】］]{0,2}|[^\r\n]*?(?:\]\]|］］|】】|(?=\r?$)))`?',
    caseSensitive: false,
    multiLine: true,
  );
  static final RegExp _runtimeContextStart = RegExp(
    r'\x60?[\[【［]+[ \t]*LUNA_CONTEXT[ \t]*[:：]|^[ \t\x60]*LUNA_CONTEXT[ \t]*[:：]',
    caseSensitive: false,
    multiLine: true,
  );

  static final RegExp _runtimeContextClose = RegExp(r'[ \t]*[\]】］]+\x60?');

  static String _stripRuntimeContext(String raw) {
    StringBuffer? clean;
    var copied = 0;
    for (final tag in _runtimeContextStart.allMatches(raw)) {
      if (tag.start < copied) continue;
      (clean ??= StringBuffer()).write(raw.substring(copied, tag.start));
      copied = _runtimeContextEnd(raw, tag.end);
    }
    if (clean == null) return raw;
    clean.write(raw.substring(copied));
    return clean.toString();
  }

  static int _runtimeContextEnd(String raw, int start) {
    var i = start;
    while (i < raw.length && raw.codeUnitAt(i) <= 0x20) {
      i++;
    }
    if (i == raw.length || raw.codeUnitAt(i) != 0x7b) {
      final newline = raw.indexOf('\n', start);
      return newline == -1 ? raw.length : newline;
    }
    var depth = 1;
    var inString = false;
    i++;
    for (; i < raw.length && depth > 0; i++) {
      final code = raw.codeUnitAt(i);
      if (inString && code == 0x5c) {
        i++;
      } else if (code == 0x22) {
        inString = !inString;
      } else if (!inString && code == 0x7b) {
        depth++;
      } else if (!inString && code == 0x7d) {
        depth--;
      }
    }
    if (i >= raw.length) return raw.length;
    final closing = _runtimeContextClose.matchAsPrefix(raw, i);
    return closing?.end ?? i;
  }

  static final RegExp _partialRequestContextRegex = RegExp(
    r'`?[\[【［]{2}[ \t]*(?:LOCAL_TI(?:M(?:E)?)?|CHAT_TI(?:M(?:E)?)?|REPLY_QU(?:O(?:T(?:E)?)?)?|LUNA_(?:C(?:O(?:N(?:T(?:E(?:X(?:T)?)?)?)?)?)?)?|U)[ \t]*(?:[\]】］]{1,2}`?|(?=\r?$))',
    caseSensitive: false,
    multiLine: true,
  );

  static final RegExp _bareRequestContextRegex = RegExp(
    r'^[ \t`]*(?:(?:LOCAL_TIME|CHAT_TIME|REPLY_QUOTE|LUNA_CONTEXT)[ \t]*[:：][^\r\n]*|U[ \t]*[:：][ \t]*[0-9]+(?:P[0-9]*)?[\]】］`]*[ \t]*(?=\r?$))',
    caseSensitive: false,
    multiLine: true,
  );

  static final RegExp _aiQuoteDirectiveRegex = RegExp(
    r'[`\\]?(?:[\[【［]+[^\S\r\n]*(?:QREF[0-9_]*(?![A-Z0-9_])|U[^\S\r\n]*(?=[:：]))[^\r\n\[【［\]】］]*|[\[【［]{2,}[^\S\r\n]*Q(?:RE?)?[^\S\r\n]*(?:[:：][^\r\n\[【［\]】］]*|(?=[\]】］`]|\r?$)))(?:[^\S\r\n]*[\]】］])*`?',
    caseSensitive: false,
    multiLine: true,
  );

  static final RegExp _bareAiQuoteDirectiveRegex = RegExp(
    r'^[ \t`]*QREF[0-9_]*[^\S\r\n]*(?:[:：][^\r\n\]】］]*[\]】］]*`?|[\]】］]+`?|`?(?=\r?$))',
    caseSensitive: false,
    multiLine: true,
  );

  static final RegExp _paceOrReactionDirectiveRegex = RegExp(
    r'[`\\]?(?:[\[【［]{2,}[^\S\r\n]*(?:PACE|REACT)(?![A-Z0-9_])'
    r'|[\[【［]+[^\S\r\n]*(?:PACE|REACT)[^\S\r\n]*(?=[:：\]】］`]|\r?$)'
    r'|[\[【［]{2,}[^\S\r\n]*(?:P(?:AC?)?|REAC?)[^\S\r\n]*(?=[:：\]】］`]|\r?$))'
    r'[^\r\n\[【［\]】］]*(?:[^\S\r\n]*[\]】］])*`?',
    caseSensitive: false,
    multiLine: true,
  );

  static final RegExp _wrappedPaceDirectiveRegex = RegExp(
    r'`?[\[【［]+[ \t]*PACE[ \t]*[:：][ \t]*\r?\n[ \t]*[ABCＡＢＣａｂｃ][ \t]*(?:[ \t]*[\]】］])+`?',
    caseSensitive: false,
  );

  static final RegExp _barePaceOrReactionDirectiveRegex = RegExp(
    r'^[ \t`]*(?:PACE|REACT)[ \t]*(?:[:：][^\r\n\]】］]*|(?=[\]】］]))[\]】］]*`?',
    caseSensitive: false,
    multiLine: true,
  );

  static final RegExp _possibleContext = RegExp(
    r'LOCAL_TI|CHAT_TI|REPLY_QU|LUNA_|QREF|PACE|REACT|[\[【［]{2,}[ \t]*(?:Q|U|P|REA)|\bU[ \t]*[:：]',
    caseSensitive: false,
  );

  // The cheap word check handles ordinary messages first. For ambiguous words
  // such as "pace" and "React", require a bracketed tag or a bare line prefix.
  static final RegExp _contextSyntax = RegExp(
    r'[\[【［]+[^\S\r\n]*(?:LOCAL_TI|CHAT_TI|REPLY_QU|LUNA_|QREF|U[^\S\r\n]*[:：]'
    r'|(?:PACE|REACT)[^\S\r\n]*(?=[:：\]】］`]|\r?$))'
    r'|[\[【［]{2,}[^\S\r\n]*(?:Q|U|P|REA)'
    r'|^[ \t`]*(?:(?:LOCAL_TIME|CHAT_TIME|REPLY_QUOTE|LUNA_CONTEXT|U)[ \t]*[:：]'
    r'|QREF[0-9_]*[^\S\r\n]*(?=[:：\]】］`]|\r?$)'
    r'|(?:PACE|REACT)[ \t]*(?=[:：\]】］]))',
    caseSensitive: false,
    multiLine: true,
  );

  static String stripRequestContext(String raw) {
    if (!_possibleContext.hasMatch(raw) || !_contextSyntax.hasMatch(raw)) {
      return raw;
    }
    return _stripRuntimeContext(raw)
        .replaceAll(_replyQuoteDirectiveRegex, '')
        .replaceAll(_timeDirectiveRegex, '')
        .replaceAll(_aiQuoteDirectiveRegex, '')
        .replaceAll(_wrappedPaceDirectiveRegex, '')
        .replaceAll(_paceOrReactionDirectiveRegex, '')
        .replaceAll(_bareAiQuoteDirectiveRegex, '')
        .replaceAll(_barePaceOrReactionDirectiveRegex, '')
        .replaceAll(_partialRequestContextRegex, '')
        .replaceAll(_bareRequestContextRegex, '');
  }

  static const String _recallHistoryNote = '【角色已撤回｜仅供续聊】';

  static final RegExp _bracketedRecall = RegExp(
    r'`?[\[【［]+[^\S\r\n]*(?:RECALL\b|RECAL\b|RECA\b|REC\b|RE?(?=[^\S\r\n]*$))[^\r\n\[\]【】［］]*(?:[^\S\r\n]*[\]】］])*`?',
    caseSensitive: false,
    multiLine: true,
  );
  static final RegExp _bareRecall = RegExp(
    r'`?\bRECALL[^\S\r\n]*[:：][^\S\r\n]*(?:shy|slip|typo)\b`?|^[^\S\r\n]*`?RECALL[^\S\r\n]*[:：][^\r\n]*',
    caseSensitive: false,
    multiLine: true,
  );

  static final RegExp _possibleRecall = RegExp(
    r'RECALL|[\[【［]+[^\S\r\n]*R|【角色已撤回｜仅供续聊】',
    caseSensitive: false,
  );

  static String stripRecallDirectives(String raw) {
    if (!_possibleRecall.hasMatch(raw)) return raw;
    final clean = raw
        .replaceAll(_bracketedRecall, '')
        .replaceAll(_bareRecall, '');
    if (!clean.contains(_recallHistoryNote)) return clean;
    return clean
        .split('\n')
        .map((line) => line.split(_recallHistoryNote).first)
        .join('\n');
  }

  static String assistantContextText(String raw, {String? recalledText}) {
    if (recalledText == null) return sanitizeAssistantVisibleText(raw);
    final clean = sanitizeAssistantVisibleText(recalledText)
        .replaceAll('\n', ' ');
    return clean.isEmpty ? '' : '$_recallHistoryNote$clean';
  }

  static final RegExp _inlineFakeMediaPlaceholderRegex = RegExp(
    r'[\[【]\s*(?:用户发(?:送)?了一张图片|对方发送了一张图片|发送了一张图片|发送了图片|发了一张图片|已发送图片)\s*[\]】]',
  );

  static final RegExp _standaloneFakeMediaLineRegex = RegExp(
    r'^`?[\[【(（]\s*(?:用户发(?:送)?了一张图片|对方发送了一张图片|发送了一张图片|发送了图片|发了一张图片|已发送图片|图片|照片|动图|image|photo|picture|gif|user\s*sent\s*an?\s*image|sent\s*an?\s*(?:image|photo))\s*[\]】)）]`?$',
    caseSensitive: false,
  );

  static final RegExp _standaloneImageJsonLineRegex = RegExp(
    r'^\{\s*"prompt"\s*:.*(?:"img2img"|\})\s*$',
    caseSensitive: false,
  );

  /// Strips any leaked silent directives or fake media placeholders from
  /// assistant-visible text.
  static String sanitizeAssistantVisibleText(String raw) {
    if (raw.isEmpty) return '';
    final String cleaned = stripRecallDirectives(stripRequestContext(raw))
        .replaceAll(_closedDirectiveRegex, '')
        .replaceAll(_unclosedGenDirectiveRegex, '')
        .replaceAll(_unclosedSingleLineDirectiveRegex, '')
        .replaceAll(_inlineFakeMediaPlaceholderRegex, '');

    final List<String> keptLines = <String>[];
    for (final String line in cleaned.split('\n')) {
      final String trimmed = line.trim();
      if (trimmed.isEmpty) continue;
      if (_standaloneFakeMediaLineRegex.hasMatch(trimmed)) continue;
      if (_standaloneImageJsonLineRegex.hasMatch(trimmed)) continue;
      keptLines.add(trimmed);
    }
    return keptLines.join('\n').trim();
  }

  /// Serializes a chat history message into a clean prompt turn body without
  /// ever injecting `[用户发送了一张图片]` (which causes LLMs to mimic the
  /// bracketed placeholder instead of emitting `[[GEN_IMAGE:...]]`).
  static String buildHistoryTurnBody({
    required bool isUser,
    required String rawText,
    required bool hasPhotos,
    required bool hasEncodedImages,
    required bool previousTurnIsSameRole,
    String? recalledText,
  }) {
    final String cleanText = isUser
        ? rawText.trim()
        : assistantContextText(rawText, recalledText: recalledText);
    if (cleanText.isNotEmpty) {
      return cleanText;
    }
    if (!hasPhotos) {
      return '';
    }
    if (isUser) {
      // If images are attached in multimodal payload, keep text empty;
      // only annotate older images beyond the vision budget without brackets.
      return hasEncodedImages ? '' : '（分享了一张图片）';
    }
    // For assistant photo-only bubbles: if the previous turn is already from
    // the assistant (e.g. caption bubble right before the photo), omit any
    // synthetic placeholder completely so the model never learns to mimic one.
    if (previousTurnIsSameRole) {
      return '';
    }
    return '给你发过去啦';
  }
}
