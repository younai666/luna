/// Client-side defense-in-depth sanitizer for hidden Luna directives and
/// legacy fake media placeholders.
///
/// Rust already parses and strips silent directives (`[[PACE:...]]`, `[[REACT:...]]`,
/// `[[STATUS:...]]`, `[[WEB_SEARCH:...]]`, `[[GEN_IMAGE:...]]`,
/// `[[GEN_GIF:...]]`, `[[REMEMBER:...]]`, `[[FORGET:...]]`) with broad format tolerance. This utility guarantees
/// that:
/// 1. No malformed/partial directive or `[用户发送了一张图片]` placeholder can
///    ever leak into a rendered chat bubble.
/// 2. Persisted dirty history from earlier versions is purified before being
///    sent back to the LLM, compacted, or ingested into character memory.
class LunaDirectiveSanitizer {
  const LunaDirectiveSanitizer._();

  static final RegExp _closedOrStartMediaDirective = RegExp(
    r'`?[\[【［]{1,2}[ \t]*(?:GEN[_ ]IMAGE|GEN[_ ]GIF|WEB[_ ]SEARCH|STATUS)[ \t]*(?:[:：]|(?=\{))',
    caseSensitive: false,
  );

  static final RegExp _timeDirectiveRegex = RegExp(
    r'`?[\[【［]+[ \t]*(?:LOCAL_TIME|CHAT_TIME)[ \t]*[:：][^\r\n\[\]【】［］]*[\]】］]{0,2}`?',
    caseSensitive: false,
  );

  static final _stickerDirective = RegExp(
    r'`?[\[【［]+[ \t]*(?:STICKER[ \t]*[:：]|STI(?:C(?:K(?:E(?:R)?)?)?)?(?=[ \t\]】］\r\n]|$))[^\r\n\]】］]*[\]】］]*`?|^[ \t`]*STICKER[ \t]*[:：][^\r\n]*',
    caseSensitive: false,
    multiLine: true,
  );
  static final _stickerCaption = RegExp(r'\[表情包(?:[:：][^\]\r\n]*)?\]');

  static String withoutStickerCaptions(String text) =>
      text.replaceAll(_stickerCaption, '');

  static final RegExp _replyOrContextStart = RegExp(
    r'\x60?[\[【［]+[ \t]*(?:LUNA_CONTEXT|REPLY_QUOTE)[ \t]*(?:[:：]|(?=\{))|^[ \t\x60]*LUNA_CONTEXT[ \t]*[:：]',
    caseSensitive: false,
    multiLine: true,
  );

  static final RegExp _directiveClose = RegExp(r'[ \t]*[\]】］]{1,2}\x60?');
  static final RegExp _contextClose = RegExp(r'[ \t]*[\]】］]+\x60?');

  static final RegExp _memoryDirectiveStart = RegExp(
    r'\x60?[\[【［]{2}[ \t]*(?:MEM(?:_(?:S(?:E(?:A(?:R(?:C(?:H)?)?)?)?)?)?)?|REM(?:E(?:M(?:B(?:E(?:R)?)?)?)?)?|FOR(?:G(?:E(?:T)?)?)?)(?=[ \t\]:：】］\x60\r\n]|$)|\x60?[\[【［][ \t]*(?:REMEMBER|FORGET|MEM_SEARCH)[ \t]*[:：]|^[ \t\x60]*(?:REMEMBER|FORGET|MEM_SEARCH)[ \t]*[:：]',
    caseSensitive: false,
    multiLine: true,
  );

  static final _lookupHeader = RegExp(r'^[^a-z]*MEM', caseSensitive: false);

  static final RegExp _hasMemoryDirective = RegExp(
    r'rem|for|mem',
    caseSensitive: false,
  );

  static String _stripMemoryDirectives(String raw, {bool lookupOnly = false}) {
    if (!_hasMemoryDirective.hasMatch(raw)) return raw;
    StringBuffer? clean;
    var copied = 0;
    for (final match in _memoryDirectiveStart.allMatches(raw)) {
      if (match.start < copied) continue;
      if (lookupOnly && !_lookupHeader.hasMatch(match[0]!)) continue;
      var end = match.end;
      var nested = false;
      while (end < raw.length) {
        final code = raw.codeUnitAt(end);
        if (code == 0x0a || code == 0x0d || _isBracketCloser(code)) break;
        nested |= _isBracketOpener(code);
        end++;
      }
      final header = match[0]!.trimLeft().replaceFirst('`', '');
      final bracketed = _isBracketOpener(header.codeUnitAt(0));
      if (!bracketed &&
          !header.toUpperCase().startsWith('FORGET') &&
          !header.toUpperCase().startsWith('MEM_SEARCH') &&
          !header.startsWith('REMEMBER') &&
          !raw.substring(match.end, end).contains('|') &&
          !raw.substring(match.end, end).contains('｜')) {
        continue;
      }
      var start = match.start;
      while (start > copied && _isBracketOpener(raw.codeUnitAt(start - 1))) {
        start--;
      }
      if (start < match.start &&
          start > copied &&
          raw.codeUnitAt(start - 1) == 0x60) {
        start--;
      }
      (clean ??= StringBuffer()).write(raw.substring(copied, start));
      if (end < raw.length && !_isBracketCloser(raw.codeUnitAt(end))) {
        // Wrapped values are malformed, but a double closer still delimits them.
        var wrappedEnd = end;
        while (wrappedEnd < raw.length) {
          final code = raw.codeUnitAt(wrappedEnd);
          if (_isBracketCloser(code) || _isBracketOpener(code)) {
            break;
          }
          wrappedEnd++;
        }
        if (wrappedEnd + 1 < raw.length &&
            _isBracketCloser(raw.codeUnitAt(wrappedEnd)) &&
            raw.codeUnitAt(wrappedEnd) == raw.codeUnitAt(wrappedEnd + 1)) {
          end = wrappedEnd;
        }
      } else if (nested) {
        for (var i = end; i + 1 < raw.length; i++) {
          final code = raw.codeUnitAt(i);
          if (code == 0x0a || code == 0x0d) break;
          if (_isBracketCloser(code) && code == raw.codeUnitAt(i + 1)) {
            end = i;
            break;
          }
        }
      }
      while (end < raw.length && _isBracketCloser(raw.codeUnitAt(end))) {
        end++;
      }
      if (end < raw.length && raw.codeUnitAt(end) == 0x60) end++;
      copied = end;
    }
    if (clean == null) return raw;
    return (clean..write(raw.substring(copied))).toString();
  }

  static bool _isBracketCloser(int code) =>
      code == 0x5d || code == 0x3011 || code == 0xff3d;

  static bool _isBracketOpener(int code) =>
      code == 0x5b || code == 0x3010 || code == 0xff3b;

  static String _stripBalancedDirectives(
    String raw,
    RegExp startPattern, {
    required bool isRequestContext,
  }) {
    StringBuffer? clean;
    var copied = 0;
    for (final match in startPattern.allMatches(raw)) {
      if (match.start < copied) continue;
      (clean ??= StringBuffer()).write(raw.substring(copied, match.start));
      copied = _balancedDirectiveEnd(
        raw,
        match,
        isRequestContext: isRequestContext,
      );
    }
    if (clean == null) return raw;
    clean.write(raw.substring(copied));
    return clean.toString();
  }

  /// Finds the end offset of a balanced `{...}` JSON payload, returning
  /// `(endIndex, isBalanced)`.
  static (int, bool) _scanBalancedJsonObject(String raw, int openBraceIndex) {
    var depth = 1;
    var inString = false;
    var i = openBraceIndex + 1;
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
    return (i, depth == 0);
  }

  static int _balancedDirectiveEnd(
    String raw,
    RegExpMatch match, {
    required bool isRequestContext,
  }) {
    final header = match.group(0)!;
    final upperHeader = header.toUpperCase();
    final start = match.end;
    final isDoubleBracket =
        header.contains('[[') || header.contains('【【') || header.contains('［［');
    final isGen = upperHeader.contains('GEN');
    final isRuntime = upperHeader.contains('LUNA_CONTEXT');

    var i = start;
    while (i < raw.length && raw.codeUnitAt(i) <= 0x20) {
      // Single-line directives only inspect JSON if it starts on the same line or
      // right after whitespace/newlines for GEN/LUNA_CONTEXT.
      if (!isGen &&
          !isRuntime &&
          (raw.codeUnitAt(i) == 0x0a || raw.codeUnitAt(i) == 0x0d)) {
        break;
      }
      i++;
    }
    if (i < raw.length && raw.codeUnitAt(i) == 0x7b) {
      final (jsonEnd, balanced) = _scanBalancedJsonObject(raw, i);
      if (!balanced) {
        if (isGen || isRuntime) return raw.length;
        final nl = raw.indexOf('\n', start);
        if (nl == -1) return raw.length;
        return nl > 0 && raw.codeUnitAt(nl - 1) == 0x0d ? nl - 1 : nl;
      }
      final closerPattern = isRequestContext ? _contextClose : _directiveClose;
      final closing = closerPattern.matchAsPrefix(raw, jsonEnd);
      return closing?.end ?? jsonEnd;
    }

    if (isRuntime) {
      final nl = raw.indexOf('\n', start);
      return nl == -1 ? raw.length : nl;
    }

    // Non-JSON payload: match up to closing brackets (prefer double closer when double-opened).
    if (isRequestContext) {
      // REPLY_QUOTE non-JSON: single-line until double closer or EOL.
      final eol = _lineEndBeforeNewline(raw, start);
      final closer = _findCloserInRange(raw, start, eol, preferDouble: true);
      return closer ?? eol;
    }

    // Media / search / status non-JSON payload.
    final searchLimit = isGen ? raw.length : _lineEndBeforeNewline(raw, start);
    final closer = _findCloserInRange(
      raw,
      start,
      searchLimit,
      preferDouble: isDoubleBracket,
    );
    if (closer != null) return closer;
    if (isGen) return raw.length;
    final nl = raw.indexOf('\n', start);
    return nl == -1 ? raw.length : nl;
  }

  static int _lineEndBeforeNewline(String raw, int from) {
    final nl = raw.indexOf('\n', from);
    if (nl == -1) {
      return (raw.isNotEmpty && raw.codeUnitAt(raw.length - 1) == 0x0d)
          ? raw.length - 1
          : raw.length;
    }
    return (nl > 0 && raw.codeUnitAt(nl - 1) == 0x0d) ? nl - 1 : nl;
  }

  static int? _findCloserInRange(
    String raw,
    int start,
    int limit, {
    required bool preferDouble,
  }) {
    if (preferDouble) {
      for (var i = start; i + 1 < limit; i++) {
        final a = raw.codeUnitAt(i);
        final b = raw.codeUnitAt(i + 1);
        if ((a == 0x5d && b == 0x5d) ||
            (a == 0x3011 && b == 0x3011) ||
            (a == 0xff3d && b == 0xff3d)) {
          var end = i + 2;
          if (end < limit && raw.codeUnitAt(end) == 0x60) end++;
          return end;
        }
      }
      if (!preferDouble) return null;
    }
    for (var i = start; i < limit; i++) {
      final a = raw.codeUnitAt(i);
      if (a == 0x5d || a == 0x3011 || a == 0xff3d) {
        var end = i + 1;
        if (end < limit) {
          final b = raw.codeUnitAt(end);
          if (b == 0x5d || b == 0x3011 || b == 0xff3d) end++;
        }
        if (end < limit && raw.codeUnitAt(end) == 0x60) end++;
        return end;
      }
    }
    return null;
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
    r'[`\\]?(?:[\[【［]{2,}[^\S\r\n]*(?:PACE|REACT|FOLLOWUP|STATE|SILENT|CHECKIN)(?![A-Z0-9_])'
    r'|[\[【［]+[^\S\r\n]*(?:PACE|REACT|FOLLOWUP|STATE|SILENT|CHECKIN)[^\S\r\n]*(?=[:：\]】］`]|\r?$)'
    r'|[\[【［]{2,}[^\S\r\n]*(?:S(?:T(?:AT?)?|I(?:L(?:EN?)?)?)?|C(?:H(?:E(?:CK?I?)?)?)?|P(?:AC?)?|REAC?|F(?:O(?:L(?:L(?:O(?:WU?)?)?)?)?)?)[^\S\r\n]*(?=[:：\]】］`]|\r?$))'
    r'[^\r\n\[【［\]】］]*(?:[^\S\r\n]*[\]】］])*`?',
    caseSensitive: false,
    multiLine: true,
  );

  static final RegExp _wrappedPaceDirectiveRegex = RegExp(
    r'`?[\[【［]+[ \t]*PACE[ \t]*[:：][ \t]*\r?\n[ \t]*[ABCＡＢＣａｂｃ][ \t]*(?:[ \t]*[\]】］])+`?',
    caseSensitive: false,
  );

  static final RegExp _barePaceOrReactionDirectiveRegex = RegExp(
    r'^[ \t`]*(?:PACE|REACT|FOLLOWUP|STATE|SILENT|CHECKIN)[ \t]*(?:[:：][^\r\n\]】］]*|(?=[\]】］]))[\]】］]*`?',
    caseSensitive: false,
    multiLine: true,
  );

  static final RegExp _possibleContext = RegExp(
    r'LOCAL_TI|CHAT_TI|REPLY_QU|LUNA_|QREF|PACE|REACT|FOLLOWUP|STATE|SILENT|CHECKIN|[\[【［]{2,}[ \t]*(?:Q|U|P|REA|F|S|C)|\bU[ \t]*[:：]',
    caseSensitive: false,
  );

  // The cheap word check handles ordinary messages first. For ambiguous words
  // such as "pace" and "React", require a bracketed tag or a bare line prefix.
  static final RegExp _contextSyntax = RegExp(
    r'[\[【［]+[^\S\r\n]*(?:LOCAL_TI|CHAT_TI|REPLY_QU|LUNA_|QREF|U[^\S\r\n]*[:：]'
    r'|(?:PACE|REACT|FOLLOWUP|STATE|SILENT|CHECKIN)[^\S\r\n]*(?=[:：\]】］`]|\r?$))'
    r'|[\[【［]{2,}[^\S\r\n]*(?:Q|U|P|REA|F|S|C)'
    r'|^[ \t`]*(?:(?:LOCAL_TIME|CHAT_TIME|REPLY_QUOTE|LUNA_CONTEXT|U)[ \t]*[:：]'
    r'|QREF[0-9_]*[^\S\r\n]*(?=[:：\]】］`]|\r?$)'
    r'|(?:PACE|REACT|FOLLOWUP|STATE|SILENT|CHECKIN)[ \t]*(?=[:：\]】］]))',
    caseSensitive: false,
    multiLine: true,
  );

  static String stripRequestContext(String raw) {
    if (!_possibleContext.hasMatch(raw) || !_contextSyntax.hasMatch(raw)) {
      return raw;
    }
    return _stripBalancedDirectives(
          raw,
          _replyOrContextStart,
          isRequestContext: true,
        )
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
    r'`?[\[【［]+[^\S\r\n]*(?:RECALL\b|RECAL\b|RECA\b|REC\b|RE?(?=[^\S\r\n]*(?:[\]】］`]+|\r?$)))[^\r\n\[\]【】［］]*(?:[^\S\r\n]*[\]】］])*`?',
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

  // Bracketed tags and bare QREF can start at the first character. For a
  // colon or closer, the lookbehind checks the character before punctuation.
  static final _storedDirectiveSyntax = RegExp(
    r'[\[【［Qq]|[:：\]】］](?<=[A-Za-z\s].)',
  );

  static String restoreAssistantText(String raw) =>
      _storedDirectiveSyntax.hasMatch(raw)
      ? _stripMemoryDirectives(
          stripRecallDirectives(stripRequestContext(raw))
              .replaceAll(_stickerDirective, ''),
          lookupOnly: true,
        )
      : raw;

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

  /// Fast single-pass scan over UTF-16 code units: detects whether [raw]
  /// contains any syntax marker that could match a directive/placeholder AND
  /// whether line-by-line trimming would leave [raw] unchanged.
  static ({bool hasTrigger, bool alreadyCleanLines}) _precheckVisibleText(
    String raw,
  ) {
    var atLineStart = true;
    var atLineTrimEdge = true;
    var alreadyCleanLines = true;
    var hasTrigger = false;
    final len = raw.length;
    for (var i = 0; i < len; i++) {
      final code = raw.codeUnitAt(i);
      if (code == 0x0a) {
        if (atLineTrimEdge) {
          // Trailing whitespace before '\n' or empty line.
          alreadyCleanLines = false;
        }
        atLineStart = true;
        atLineTrimEdge = true;
        continue;
      }
      if (code == 0x5b || // [
          code == 0x3010 || // 【
          code == 0xff3b || // ［
          code == 0x3a || // :
          code == 0xff1a || // ：
          code == 0x28 || // (
          code == 0xff08 || // （
          code == 0x7b) {
        hasTrigger = true;
        break;
      }
      final isWs =
          code <= 0x20 || code == 0x3000 || code == 0x00a0 || code == 0xfeff;
      if (isWs) {
        if (atLineStart || i + 1 == len) {
          alreadyCleanLines = false;
        }
        atLineTrimEdge = true;
      } else {
        if (atLineStart && (code == 0x51 || code == 0x71)) {
          // Bare `QREF` at line start without brackets or colon.
          hasTrigger = true;
          break;
        }
        atLineStart = false;
        atLineTrimEdge = false;
      }
    }
    if (atLineTrimEdge) {
      alreadyCleanLines = false;
    }
    return (hasTrigger: hasTrigger, alreadyCleanLines: alreadyCleanLines);
  }

  static final _chatBlockLayout = RegExp(
    r'~~~|\$\$|\\[\[\]]|^[ \t]*(?:>|[-*+] |#{1,3} |[0-9]+[.)] |[^\r\n|]*\|[^\r\n|]*\|)|^(?: {4}|\t)\S',
    multiLine: true,
  );

  /// Strips any leaked silent directives or fake media placeholders from
  /// assistant-visible text.
  static String sanitizeAssistantVisibleText(String raw) {
    if (raw.isEmpty) return '';
    final precheck = _precheckVisibleText(raw);
    if (!precheck.hasTrigger && precheck.alreadyCleanLines) {
      return raw;
    }

    final String cleaned;
    if (!precheck.hasTrigger) {
      cleaned = raw;
    } else {
      final afterContext = stripRecallDirectives(
        _stripMemoryDirectives(stripRequestContext(raw)),
      );
      final afterMedia = _stripBalancedDirectives(
        afterContext,
        _closedOrStartMediaDirective,
        isRequestContext: false,
      );
      cleaned = afterMedia
          .replaceAll(_stickerDirective, '')
          .replaceAll(_inlineFakeMediaPlaceholderRegex, '');
    }

    final preserveLayout =
        cleaned.contains("```") || _chatBlockLayout.hasMatch(cleaned);
    final List<String> keptLines = <String>[];
    for (final String line in cleaned.split('\n')) {
      final String trimmed = line.trim();
      if (trimmed.isEmpty && !preserveLayout) continue;
      if (precheck.hasTrigger) {
        if (_standaloneFakeMediaLineRegex.hasMatch(trimmed)) continue;
        if (_standaloneImageJsonLineRegex.hasMatch(trimmed)) continue;
      }
      keptLines.add(preserveLayout ? line : trimmed);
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
