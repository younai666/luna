import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_directive_sanitizer.dart';

void main() {
  group('LunaDirectiveSanitizer.sanitizeAssistantVisibleText', () {
    test('strips single-bracket, double-bracket, and malformed directives', () {
      const String raw =
          '那我再发一次，你仔细点看\n'
          '[STATUS: 正在对镜拍一张]\n'
          '[GEN_IMAGE: {"prompt":"A cute catgirl, soft pastel tones""img2img": false}]';
      expect(
        LunaDirectiveSanitizer.sanitizeAssistantVisibleText(raw),
        '那我再发一次，你仔细点看',
      );
    });

    test('strips truncated unclosed directives and preserves normal text', () {
      const String raw =
          '等我一下呀 [微笑]\n'
          '[STATUS: 翻相册挑自拍中\n'
          '马上就好\n'
          '[[GEN_IMAGE: {"prompt":"truncated json';
      expect(
        LunaDirectiveSanitizer.sanitizeAssistantVisibleText(raw),
        '等我一下呀 [微笑]\n马上就好',
      );
    });

    test('strips fake media placeholders echoed by models', () {
      const String raw = '行吧，那我再发一张\n[用户发送了一张图片]\n[图片]';
      expect(
        LunaDirectiveSanitizer.sanitizeAssistantVisibleText(raw),
        '行吧，那我再发一张',
      );
    });
  });

  group('LunaDirectiveSanitizer.buildHistoryTurnBody', () {
    test('never emits [用户发送了一张图片] for assistant or user photo bubbles', () {
      final String assistantAfterText =
          LunaDirectiveSanitizer.buildHistoryTurnBody(
            isUser: false,
            rawText: '',
            hasPhotos: true,
            hasEncodedImages: false,
            previousTurnIsSameRole: true,
          );
      expect(assistantAfterText, isEmpty);

      final String assistantStandalonePhoto =
          LunaDirectiveSanitizer.buildHistoryTurnBody(
            isUser: false,
            rawText: '',
            hasPhotos: true,
            hasEncodedImages: false,
            previousTurnIsSameRole: false,
          );
      expect(assistantStandalonePhoto, isNot(contains('用户发送了一张图片')));
      expect(assistantStandalonePhoto, isNot(contains('[')));

      final String userOldPhoto = LunaDirectiveSanitizer.buildHistoryTurnBody(
        isUser: true,
        rawText: '',
        hasPhotos: true,
        hasEncodedImages: false,
        previousTurnIsSameRole: false,
      );
      expect(userOldPhoto, isNot(contains('[')));
      expect(userOldPhoto, isNotEmpty);

      final String userEncodedPhoto =
          LunaDirectiveSanitizer.buildHistoryTurnBody(
            isUser: true,
            rawText: '',
            hasPhotos: true,
            hasEncodedImages: true,
            previousTurnIsSameRole: false,
          );
      expect(userEncodedPhoto, isEmpty);
    });

    test('purifies dirty persisted assistant history turns', () {
      final String purified = LunaDirectiveSanitizer.buildHistoryTurnBody(
        isUser: false,
        rawText: '[STATUS: 正在对镜拍一张]\n[用户发送了一张图片]',
        hasPhotos: false,
        hasEncodedImages: false,
        previousTurnIsSameRole: false,
      );
      expect(purified, isEmpty);
    });
  });
}
