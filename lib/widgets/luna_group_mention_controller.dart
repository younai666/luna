import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/models/luna_group_mentions.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/theme/luna_theme.dart';

typedef LunaMentionQuery = ({int start, int end, String text});

class LunaGroupMentionController extends TextEditingController {
  static const everyone = '所有人';
  static final _separator = RegExp(r'\s');
  List<LunaMentionRange> _mentions = const [];

  List<LunaMentionRange> get mentions => _mentions;

  List<String> get mentionedCardIds => [
    ...{for (final mention in _mentions) ?mention.cardId},
  ];

  bool get isMentionAll => _mentions.any((mention) => mention.cardId == null);

  late final TextInputFormatter backspaceFormatter =
      TextInputFormatter.withFunction((before, after) {
        final caret = before.selection.end;
        if (!before.selection.isCollapsed ||
            !after.selection.isCollapsed ||
            _composing(before) ||
            _composing(after) ||
            caret < 1 ||
            after.selection.end != caret - 1 ||
            after.text.length != before.text.length - 1) {
          return after;
        }
        for (final mention in _mentions) {
          if (mention.end == caret &&
              after.text == before.text.replaceRange(caret - 1, caret, '')) {
            return TextEditingValue(
              text: before.text.replaceRange(mention.start, caret, ''),
              selection: TextSelection.collapsed(offset: mention.start),
            );
          }
        }
        return after;
      });

  LunaMentionQuery? get query {
    final caret = selection.end;
    if (!selection.isCollapsed || caret <= 0 || _composing(value)) return null;
    for (var i = caret - 1; i >= 0; i--) {
      final char = text[i];
      if (_separator.hasMatch(char)) return null;
      if (char != '@' && char != '＠') continue;
      if (_mentions.any((mention) => mention.start <= i && i < mention.end)) {
        return null;
      }
      return (start: i, end: caret, text: text.substring(i + 1, caret));
    }
    return null;
  }

  bool insertMention(LunaMentionQuery expected, String nickname, String? id) {
    if (expected != query) return false;
    _insertMention(expected.start, expected.end, nickname, id);
    return true;
  }

  bool insertAtSelection(String nickname, String cardId) {
    if (_composing(value)) return false;
    if (query case final active?) {
      return insertMention(active, nickname, cardId);
    }

    var start = selection.isValid ? selection.start : text.length;
    var end = selection.isValid ? selection.end : text.length;
    for (final mention in _mentions) {
      if (mention.start < start && start < mention.end) {
        start = start == end ? mention.end : mention.start;
        end = math.max(start, end);
      }
      if (mention.start < end && end < mention.end) end = mention.end;
    }
    _insertMention(start, end, nickname, cardId);
    return true;
  }

  void _insertMention(int from, int to, String nickname, String? id) {
    final label = '@$nickname ';
    final end = from + label.length;
    final range = (start: from, end: end, cardId: id);
    final replacement = text.replaceRange(from, to, label);
    _replaceRanges(from, to, end - to, add: range);
    super.value = TextEditingValue(
      text: replacement,
      selection: TextSelection.collapsed(offset: end),
    );
  }

  void restore(String text, List<LunaMentionRange> mentions) {
    _mentions = List.unmodifiable(mentions);
    super.value = TextEditingValue(
      text: text,
      selection: TextSelection.collapsed(offset: text.length),
    );
  }

  @override
  set value(TextEditingValue next) {
    final before = value;
    if (before.text != next.text && _mentions.isNotEmpty) {
      final (start, oldEnd, newEnd) = _edit(before, next);
      _replaceRanges(start, oldEnd, newEnd - oldEnd);
    }
    super.value = next;
  }

  static bool _composing(TextEditingValue value) =>
      value.isComposingRangeValid && !value.composing.isCollapsed;

  static (int, int, int) _edit(
    TextEditingValue before,
    TextEditingValue after,
  ) {
    final oldText = before.text;
    final newText = after.text;
    // Prefer the caret's edit location when an adjacent run has identical text.
    if (before.selection.isValid &&
        after.selection.isValid &&
        after.selection.isCollapsed) {
      final start = math.min(before.selection.start, after.selection.start);
      final newEnd = after.selection.end;
      final oldEnd = oldText.length - (newText.length - newEnd);
      if (oldEnd >= before.selection.end &&
          oldEnd <= oldText.length &&
          newEnd <= newText.length &&
          oldText.startsWith(newText.substring(0, start)) &&
          oldText.substring(oldEnd) == newText.substring(newEnd)) {
        return (start, oldEnd, newEnd);
      }
    }

    var start = 0;
    var oldEnd = oldText.length;
    var newEnd = newText.length;
    final prefixLimit = math.min(oldEnd, newEnd);
    while (start < prefixLimit &&
        oldText.codeUnitAt(start) == newText.codeUnitAt(start)) {
      start++;
    }
    while (oldEnd > start &&
        newEnd > start &&
        oldText.codeUnitAt(oldEnd - 1) == newText.codeUnitAt(newEnd - 1)) {
      oldEnd--;
      newEnd--;
    }
    return (start, oldEnd, newEnd);
  }

  void _replaceRanges(
    int start,
    int oldEnd,
    int delta, {
    LunaMentionRange? add,
  }) {
    _mentions = List.unmodifiable([
      for (final range in _mentions)
        if (range.end <= start) range,
      ?add,
      for (final range in _mentions)
        if (range.start >= oldEnd)
          (
            start: range.start + delta,
            end: range.end + delta,
            cardId: range.cardId,
          ),
    ]);
  }

  @override
  TextSpan buildTextSpan({
    required BuildContext context,
    TextStyle? style,
    required bool withComposing,
  }) {
    if (_mentions.isEmpty) {
      return super.buildTextSpan(
        context: context,
        style: style,
        withComposing: withComposing,
      );
    }
    final accent = LunaColors.accentOnGlass(
      context,
      Color(LunaRustBridge.appearanceConfig.value.accentColor),
    );
    final composing = withComposing && _composing(value)
        ? value.composing
        : TextRange.empty;
    final parts = <TextSpan>[];
    void span(int start, int end, {Color? color}) {
      if (start == end) return;
      final from = composing.start.clamp(start, end);
      final to = composing.end.clamp(start, end);
      if (from > start) {
        parts.add(
          TextSpan(
            text: text.substring(start, from),
            style: TextStyle(color: color),
          ),
        );
      }
      if (to > from) {
        parts.add(
          TextSpan(
            text: text.substring(from, to),
            style: TextStyle(
              color: color,
              decoration: TextDecoration.underline,
            ),
          ),
        );
      }
      if (end > to) {
        parts.add(
          TextSpan(
            text: text.substring(to, end),
            style: TextStyle(color: color),
          ),
        );
      }
    }

    var start = 0;
    for (final mention in _mentions) {
      span(start, mention.start);
      span(mention.start, mention.end, color: accent);
      start = mention.end;
    }
    span(start, text.length);
    return TextSpan(style: style, children: parts);
  }
}
