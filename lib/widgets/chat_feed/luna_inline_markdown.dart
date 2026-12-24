import 'package:flutter/material.dart';

/// Fast check before building rich spans so plain messages stay on raw [Text].
bool hasLunaMarkdownSyntax(String text) {
  if (text.length < 3) return false;
  bool hasCandidate = false;
  for (int i = 0; i < text.length; i++) {
    final int code = text.codeUnitAt(i);
    if (code == 0x60 /* ` */ ||
        code == 0x2A /* * */ ||
        code == 0x5F /* _ */ ||
        code == 0x7E /* ~ */) {
      hasCandidate = true;
      break;
    }
  }
  if (!hasCandidate) return false;
  return _parseMarkdown(text).hasFormatting;
}

/// Renders lightweight inline chat Markdown (`**bold**`, `__bold__`, `*italic*`,
/// `~~strike~~`, `` `code` ``, and fenced ```` ```code``` ```` blocks) without
/// mutating the underlying message text or risking backtracking regexes.
///
/// Unclosed delimiters and math expressions such as `2 * 3 = 6` remain literal.
/// Optional [mentionRanges] highlight group `@mentions` on original offsets.
List<InlineSpan> buildLunaMarkdownSpans({
  required String text,
  required TextStyle baseStyle,
  required Color foreground,
  required Color mentionColor,
  List<TextRange> mentionRanges = const <TextRange>[],
}) {
  final _ParsedMarkdown parsed = _parseMarkdown(text);
  final List<_StyledRun> runs = parsed.runs;
  final List<InlineSpan> spans = <InlineSpan>[];

  for (final _StyledRun run in runs) {
    final TextStyle style = _styleForRun(
      baseStyle: baseStyle,
      foreground: foreground,
      kind: run.kind,
    );
    if (mentionRanges.isEmpty) {
      spans.add(TextSpan(text: run.text, style: style));
      continue;
    }
    int cursor = run.start;
    final int runEnd = run.end;
    for (final TextRange range in mentionRanges) {
      if (range.end <= cursor) continue;
      if (range.start >= runEnd) break;
      final int hiStart = range.start < cursor ? cursor : range.start;
      final int hiEnd = range.end > runEnd ? runEnd : range.end;
      if (hiStart > cursor) {
        spans.add(
          TextSpan(
            text: text.substring(cursor, hiStart),
            style: style,
          ),
        );
      }
      spans.add(
        TextSpan(
          text: text.substring(hiStart, hiEnd),
          style: style.copyWith(
            color: mentionColor,
            fontWeight: FontWeight.w600,
          ),
        ),
      );
      cursor = hiEnd;
    }
    if (cursor < runEnd) {
      spans.add(TextSpan(text: text.substring(cursor, runEnd), style: style));
    }
  }
  return spans;
}

enum _RunKind { plain, bold, italic, strike, inlineCode, codeBlock }

class _StyledRun {
  const _StyledRun({
    required this.start,
    required this.end,
    required this.text,
    required this.kind,
  });

  final int start;
  final int end;
  final String text;
  final _RunKind kind;
}

class _ParsedMarkdown {
  const _ParsedMarkdown(this.runs, this.hasFormatting);

  final List<_StyledRun> runs;
  final bool hasFormatting;
}

TextStyle _styleForRun({
  required TextStyle baseStyle,
  required Color foreground,
  required _RunKind kind,
}) => switch (kind) {
  _RunKind.plain => baseStyle,
  _RunKind.bold => baseStyle.copyWith(fontWeight: FontWeight.w700),
  _RunKind.italic => baseStyle.copyWith(fontStyle: FontStyle.italic),
  _RunKind.strike => baseStyle.copyWith(decoration: TextDecoration.lineThrough),
  _RunKind.inlineCode => baseStyle.copyWith(
    fontFamily: 'monospace',
    fontSize: (baseStyle.fontSize ?? 16.0) * 0.90,
    backgroundColor: foreground.withValues(alpha: 0.11),
  ),
  _RunKind.codeBlock => baseStyle.copyWith(
    fontFamily: 'monospace',
    fontSize: (baseStyle.fontSize ?? 16.0) * 0.88,
    height: 1.45,
    backgroundColor: foreground.withValues(alpha: 0.09),
  ),
};

bool _isWhitespace(int code) =>
    code == 0x20 || code == 0x09 || code == 0x0A || code == 0x0D;

int _findClosing(String text, String marker, int from) {
  int pos = from;
  while (pos <= text.length - marker.length) {
    final int idx = text.indexOf(marker, pos);
    if (idx < 0) return -1;
    if (idx > from) {
      if (marker == '*' && text.codeUnitAt(idx - 1) == 0x2A) {
        pos = idx + 1;
        continue;
      }
      if (marker == '*' &&
          idx + 1 < text.length &&
          text.codeUnitAt(idx + 1) == 0x2A) {
        pos = idx + 2;
        continue;
      }
      return idx;
    }
    pos = idx + 1;
  }
  return -1;
}

_ParsedMarkdown _parseMarkdown(String text) {
  final List<_StyledRun> runs = <_StyledRun>[];
  bool hasFormatting = false;
  int plainStart = 0;
  int i = 0;

  void flushPlain(int end) {
    if (end > plainStart) {
      runs.add(
        _StyledRun(
          start: plainStart,
          end: end,
          text: text.substring(plainStart, end),
          kind: _RunKind.plain,
        ),
      );
    }
  }

  while (i < text.length) {
    final int code = text.codeUnitAt(i);

    // Fenced code block: ```...```
    if (code == 0x60 && text.startsWith('```', i)) {
      final int contentStart = i + 3;
      final int close = text.indexOf('```', contentStart);
      if (close > contentStart) {
        int innerStart = contentStart;
        final int firstNl = text.indexOf('\n', contentStart);
        if (firstNl >= contentStart && firstNl < close) {
          final String info = text.substring(contentStart, firstNl).trim();
          if (info.isEmpty || RegExp(r'^[A-Za-z0-9_+-]+$').hasMatch(info)) {
            innerStart = firstNl + 1;
          }
        }
        int innerEnd = close;
        if (innerEnd > innerStart && text.codeUnitAt(innerEnd - 1) == 0x0A) {
          innerEnd--;
        }
        if (innerEnd > innerStart) {
          flushPlain(i);
          runs.add(
            _StyledRun(
              start: innerStart,
              end: innerEnd,
              text: text.substring(innerStart, innerEnd),
              kind: _RunKind.codeBlock,
            ),
          );
          hasFormatting = true;
          i = close + 3;
          plainStart = i;
          continue;
        }
      }
    }

    // Inline code: `...` (single line)
    if (code == 0x60) {
      final int close = text.indexOf('`', i + 1);
      if (close > i + 1) {
        final String inner = text.substring(i + 1, close);
        if (!inner.contains('\n')) {
          flushPlain(i);
          runs.add(
            _StyledRun(
              start: i + 1,
              end: close,
              text: inner,
              kind: _RunKind.inlineCode,
            ),
          );
          hasFormatting = true;
          i = close + 1;
          plainStart = i;
          continue;
        }
      }
    }

    // Bold: **...** or __...__
    if ((code == 0x2A && text.startsWith('**', i)) ||
        (code == 0x5F && text.startsWith('__', i))) {
      final String marker = text.substring(i, i + 2);
      final int innerStart = i + 2;
      if (innerStart < text.length && !_isWhitespace(text.codeUnitAt(innerStart))) {
        final int close = text.indexOf(marker, innerStart);
        if (close > innerStart && !_isWhitespace(text.codeUnitAt(close - 1))) {
          final String inner = text.substring(innerStart, close);
          if (!inner.contains('\n\n')) {
            flushPlain(i);
            runs.add(
              _StyledRun(
                start: innerStart,
                end: close,
                text: inner,
                kind: _RunKind.bold,
              ),
            );
            hasFormatting = true;
            i = close + 2;
            plainStart = i;
            continue;
          }
        }
      }
    }

    // Strikethrough: ~~...~~
    if (code == 0x7E && text.startsWith('~~', i)) {
      final int innerStart = i + 2;
      if (innerStart < text.length && !_isWhitespace(text.codeUnitAt(innerStart))) {
        final int close = text.indexOf('~~', innerStart);
        if (close > innerStart && !_isWhitespace(text.codeUnitAt(close - 1))) {
          final String inner = text.substring(innerStart, close);
          if (!inner.contains('\n')) {
            flushPlain(i);
            runs.add(
              _StyledRun(
                start: innerStart,
                end: close,
                text: inner,
                kind: _RunKind.strike,
              ),
            );
            hasFormatting = true;
            i = close + 2;
            plainStart = i;
            continue;
          }
        }
      }
    }

    // Italic: *...* (avoid math like `2 * 3 = 6`)
    if (code == 0x2A && !text.startsWith('**', i)) {
      final int innerStart = i + 1;
      final bool precededBySpaceOrStart =
          i == 0 || !_isWordChar(text.codeUnitAt(i - 1));
      if (precededBySpaceOrStart &&
          innerStart < text.length &&
          !_isWhitespace(text.codeUnitAt(innerStart))) {
        final int close = _findClosing(text, '*', innerStart);
        if (close > innerStart && !_isWhitespace(text.codeUnitAt(close - 1))) {
          final String inner = text.substring(innerStart, close);
          if (!inner.contains('\n')) {
            flushPlain(i);
            runs.add(
              _StyledRun(
                start: innerStart,
                end: close,
                text: inner,
                kind: _RunKind.italic,
              ),
            );
            hasFormatting = true;
            i = close + 1;
            plainStart = i;
            continue;
          }
        }
      }
    }

    i++;
  }

  flushPlain(text.length);
  return _ParsedMarkdown(runs, hasFormatting);
}

bool _isWordChar(int code) =>
    (code >= 0x30 && code <= 0x39) ||
    (code >= 0x41 && code <= 0x5A) ||
    (code >= 0x61 && code <= 0x7A);
