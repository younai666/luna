import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/widgets/chat_feed/luna_inline_markdown.dart';

void main() {
  const baseStyle = TextStyle(fontSize: 16, color: Colors.black);

  test('hasLunaMarkdownSyntax short-circuits plain text and math', () {
    expect(hasLunaMarkdownSyntax('你好呀，今天吃什么？'), isFalse);
    expect(hasLunaMarkdownSyntax('2 * 3 = 6'), isFalse);
    expect(hasLunaMarkdownSyntax('只有一个 * 星号'), isFalse);
    expect(hasLunaMarkdownSyntax('a_b_c'), isFalse);
    expect(hasLunaMarkdownSyntax(''), isFalse);
    expect(hasLunaMarkdownSyntax('**'), isFalse);
  });

  test('parses bold, italic, strike, inline code and fenced code blocks', () {
    const sample =
        '看看 **橙色橘猫** 和 *微微发亮*，还有 ~~划掉~~ 与 `print(1)`\n```dart\nfinal a = 1;\n```';
    expect(hasLunaMarkdownSyntax(sample), isTrue);

    final spans = buildLunaMarkdownSpans(
      text: sample,
      baseStyle: baseStyle,
      foreground: Colors.black,
      mentionColor: Colors.blue,
    );

    final textSpans = spans.whereType<TextSpan>().toList();
    expect(
      textSpans.any(
        (s) => s.text == '橙色橘猫' && s.style?.fontWeight == FontWeight.w700,
      ),
      isTrue,
    );
    expect(
      textSpans.any(
        (s) => s.text == '微微发亮' && s.style?.fontStyle == FontStyle.italic,
      ),
      isTrue,
    );
    expect(
      textSpans.any(
        (s) =>
            s.text == '划掉' &&
            s.style?.decoration == TextDecoration.lineThrough,
      ),
      isTrue,
    );
    expect(
      textSpans.any(
        (s) => s.text == 'print(1)' && s.style?.fontFamily == 'monospace',
      ),
      isTrue,
    );
    expect(
      textSpans.any(
        (s) => s.text == 'final a = 1;' && s.style?.fontFamily == 'monospace',
      ),
      isTrue,
    );
  });

  test('preserves mention highlighting across markdown spans', () {
    const sample = 'hi @Luna **欢迎**';
    final mentionStart = sample.indexOf('@Luna');
    final spans = buildLunaMarkdownSpans(
      text: sample,
      baseStyle: baseStyle,
      foreground: Colors.black,
      mentionColor: Colors.teal,
      mentionRanges: [TextRange(start: mentionStart, end: mentionStart + 5)],
    );
    final textSpans = spans.whereType<TextSpan>().toList();
    expect(
      textSpans.any((s) => s.text == '@Luna' && s.style?.color == Colors.teal),
      isTrue,
    );
    expect(
      textSpans.any(
        (s) => s.text == '欢迎' && s.style?.fontWeight == FontWeight.w700,
      ),
      isTrue,
    );
  });
}
