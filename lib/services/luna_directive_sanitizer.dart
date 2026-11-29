/// Client-side defense-in-depth sanitizer for hidden Luna directives and
/// legacy fake media placeholders.
///
/// Rust already parses and strips silent directives (`[[REACT:...]]`,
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
    r'`?[\[【]{1,2}\s*(?:GEN[_ ]IMAGE|GEN[_ ]GIF|WEB[_ ]SEARCH|STATUS|REACT)\s*(?:[:：]|(?=\{))[\s\S]*?[\]】]{1,2}`?',
    caseSensitive: false,
  );

  static final RegExp _unclosedGenDirectiveRegex = RegExp(
    r'`?[\[【]{1,2}\s*(?:GEN[_ ]IMAGE|GEN[_ ]GIF)\s*(?:[:：]|(?=\{))[\s\S]*$',
    caseSensitive: false,
  );

  static final RegExp _unclosedSingleLineDirectiveRegex = RegExp(
    r'`?[\[【]{1,2}\s*(?:WEB[_ ]SEARCH|STATUS|REACT)\s*[:：][^\n]*',
    caseSensitive: false,
  );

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
    String cleaned = raw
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
  }) {
    final String cleanText = isUser
        ? rawText.trim()
        : sanitizeAssistantVisibleText(rawText);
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
