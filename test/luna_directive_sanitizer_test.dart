import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_directive_sanitizer.dart';

void main() {
  test('hides nested Luna context and truncated echoes', () {
    const value =
        '[[LUNA_CONTEXT:{"background":{"observations":["私密内容 ]]"]}}]]';
    expect(
      LunaDirectiveSanitizer.sanitizeAssistantVisibleText(
        '前句 $value 后句\n[[LUNA_CONTEX\nLUNA_CONTEXT: {"broken":',
      ),
      '前句  后句',
    );
    expect(
      LunaDirectiveSanitizer.sanitizeAssistantVisibleText(
        '前句\n[[LUNA_CONTEXT:{\n"background":"勿回显',
      ),
      '前句',
    );
  });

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

    test('strips time notes and preserves the time stated in chat', () {
      const raw =
          '早上好 `[[LOCAL_TIME:2026-11-30T08:15:00+09:00]]`\n'
          '［local_time：2026-11-30T08:15:00+09:00\n'
          '现在是早上 8:15。';
      expect(
        LunaDirectiveSanitizer.assistantContextText(raw),
        '早上好\n现在是早上 8:15。',
      );
    });

    test('hides quote notes, including bracketed text and partial echoes', () {
      const raw =
          '这周末怎么样 `[[REPLY_QUOTE:{"text":"去海边[约定]"}]]`\n'
          '［［reply_quote：{"text":"残缺\n'
          '[[REPLY_QUO\n我也有空';
      expect(
        LunaDirectiveSanitizer.sanitizeAssistantVisibleText(raw),
        '这周末怎么样\n我也有空',
      );
    });

    test('strips fake media placeholders echoed by models', () {
      const String raw = '行吧，那我再发一张\n[用户发送了一张图片]\n[图片]';
      expect(
        LunaDirectiveSanitizer.sanitizeAssistantVisibleText(raw),
        '行吧，那我再发一张',
      );
    });

    test(
      'hides malformed active reply tags without changing ordinary prose',
      () {
        const raw =
            '[[QREF:9]]\n'
            '那句吗 `［u：2p1］`\n'
            '[[QR\n'
            'qref:2]]是这个 [QR code]\n'
            'U: 我平时这么写';
        expect(
          LunaDirectiveSanitizer.sanitizeAssistantVisibleText(raw),
          '那句吗\n是这个 [QR code]\nU: 我平时这么写',
        );
      },
    );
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
