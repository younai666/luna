import 'package:flutter_test/flutter_test.dart';
import 'package:luna/services/luna_directive_sanitizer.dart';

void main() {
  test(
    'hides private memory lookups in bubbles and restored assistant history',
    () {
      for (final tag in [
        '[[MEM_SEARCH:书架]]',
        '`【【MEM_SEARCH：旧照片｜2026-01-01｜2026-01-31】】`',
        '[[MEM_SEA',
        '[[MEM_SEARCH:旧住址',
      ]) {
        final text = '嗯$tag';
        expect(LunaDirectiveSanitizer.sanitizeAssistantVisibleText(text), '嗯');
        expect(LunaDirectiveSanitizer.restoreAssistantText(text), '嗯');
      }
    },
  );
  test(
    'keeps Markdown indentation and blank lines during directive cleanup',
    () {
      const code =
          '示例：\n```python\nif True:\n    print(1)\n\n    print(2)\n```';
      const list = '- 第一项\n  - 子项\n\n- 第二项';
      for (final markdown in [code, list]) {
        expect(
          LunaDirectiveSanitizer.sanitizeAssistantVisibleText(
            '[[QREF:1]]\n$markdown',
          ),
          markdown,
        );
      }
    },
  );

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

  group('LunaDirectiveSanitizer.stripRequestContext', () {
    test('history fast path preserves both legacy cleanup passes', () {
      for (final raw in [
        '普通的多语言消息🌙\nPlain text.',
        '前句\r\n  `qReF_2\r\n后句',
        '前句\nREACT】\n后句',
        '前句：一段普通对白\nRECALL\u00a0：shy',
        '前句\n  LOCAL_TIME ：2026-12-01T08:15:00',
        '前句［RECALL：shy］【角色已撤回｜仅供续聊】历史',
        '前句［［LUNA_CONTEXT：{"value":"隐藏"}］］后句',
      ]) {
        expect(
          LunaDirectiveSanitizer.restoreAssistantText(raw),
          LunaDirectiveSanitizer.stripRecallDirectives(
            LunaDirectiveSanitizer.stripRequestContext(raw),
          ),
          reason: raw,
        );
      }
    });

    test('returns ordinary prose with directive-like words intact', () {
      for (final original in [
        '你好。',
        'Pace yourself [pace notes].',
        'React is a library; U: is a drive label.',
        'This paragraph mentions LOCAL_TIME, CHAT_TIME, QREF and LUNA_CONTEXT.',
        '  我记得 [Friday] 的事情。\r\n继续。 ',
      ]) {
        expect(
          identical(
            LunaDirectiveSanitizer.stripRequestContext(original),
            original,
          ),
          isTrue,
        );
      }
    });

    test('preserves cleanup precedence and text after each hidden tag', () {
      for (final (raw, expected) in [
        (
          r'`［［LUNA_CONTEXT：{"background":{"notes":["literal ]] and \"text\""]}} ］］`REACT:🌙]]接着说',
          '接着说',
        ),
        ('前文`[[REPLY_QUOTE:{"text":"[今晚] [[PACE:B]]"}]]`后文', '前文后文'),
        (
          '前文[[PACE:\r\nＢ ］ ］接着说\n  `qref_2]]旧话\n[[LOCAL_TI]]日常\n[u：7p2]正文',
          '前文接着说\n旧话\n日常\n正文',
        ),
        ('　［［　qref ： ２ ］ ］［［ REACT ： 🌙 ］ ］[[PACE:B]]正文', '　正文'),
        ('前文\n[[LUNA_CONTEXT:{"background":{"notes":["勿回显', '前文\n'),
        ('前文\nLOCAL_TIME：12:30\n\tU: 4p2\n[[REA\n后文', '前文\n\n\n\n后文'),
      ]) {
        expect(
          LunaDirectiveSanitizer.stripRequestContext(raw),
          expected,
          reason: raw,
        );
      }
    });
  });

  group('LunaDirectiveSanitizer.sanitizeAssistantVisibleText', () {
    test('hides complete, echoed and incomplete memory tags', () {
      const raw =
          '收到`[[REMEMBER:饮品偏好|用户爱喝桂花乌龙]]`。\n'
          '［［remember：宠物｜用户养猫。］］\n'
          '[REMEMBER:broken|私密文字]\n'
          'REMEMBER:bare|也隐藏\n'
          '[[REMEM\n'
          '[[REMEMBER:wrapped|\n私密内容继续]]\n'
          '[[REPLY_QUOTE:{"source":"user","text":"[[REMEMBER:a|秘密]]"}]]\n'
          '下次聊。\n[[REMEMBER:bad|未结束';
      expect(
        LunaDirectiveSanitizer.sanitizeAssistantVisibleText(raw),
        '收到。\n下次聊。',
      );
      expect(LunaDirectiveSanitizer.assistantContextText(raw), '收到。\n下次聊。');
      const plain = 'Remember: we should head home soon.';
      expect(LunaDirectiveSanitizer.sanitizeAssistantVisibleText(plain), plain);
    });

    test(
      'keeps forget selectors out of bubbles and saved assistant context',
      () {
        const raw =
            '正文[[FORGET:索引关键词]]\n'
            '［［ forget ： 私密资料 ］］\n'
            '[FORGET:错误引号]\n'
            'forget:无括号标签\n'
            '[[FORGET:\n多行目标]]\n'
            '[[FOR\n后句。';
        expect(
          LunaDirectiveSanitizer.sanitizeAssistantVisibleText(raw),
          '正文\n后句。',
        );
        expect(LunaDirectiveSanitizer.assistantContextText(raw), '正文\n后句。');
        expect(LunaDirectiveSanitizer.assistantContextText('正文\n[[FOR'), '正文');
      },
    );

    test('strips single-bracket, double-bracket, and malformed directives', () {
      const String raw =
          '那我再发一次，你仔细点看\n'
          '[STATUS: 正在对镜拍一张]\n'
          '[GEN_IMAGE: {"prompt":"A cute catgirl, soft pastel tones""img2img": false}]\n'
          '［［GEN_IMAGE:{"prompt":"white [cat] ears ] inside JSON","img2img":false}］］';
      expect(
        LunaDirectiveSanitizer.sanitizeAssistantVisibleText(raw),
        '那我再发一次，你仔细点看',
      );
    });

    test('handles long malformed REPLY_QUOTE without ReDoS and fast-paths plain text', () {
      final evil =
          '[[REPLY_QUOTE: {"id":1,"text":"${'a' * 2000}'
          ' \\"quoted\\" [inner]]]\n正文保留';
      expect(LunaDirectiveSanitizer.sanitizeAssistantVisibleText(evil), '正文保留');

      const plain = '今天晚霞好好看\n要不要一起散散步';
      expect(
        identical(
          LunaDirectiveSanitizer.sanitizeAssistantVisibleText(plain),
          plain,
        ),
        isTrue,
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

    test('strips historical time anchors and echoed gap metadata', () {
      const raw =
          '早上好 `［［chat_time：2026-12-01 08:15］］`\n'
          'CHAT_TIME:2026-12-01 08:15\n'
          '［CHAT_TIME：2026-12-01 08:35\n'
          '[[CHAT_TI\n'
          '[[LUNA_CONTEXT:{"time_gap":{"previous_at":"2026-12-01 08:15",'
          '"current_at":"2026-12-01 08:35","elapsed":"20分钟"}}]]\n'
          '现在是早上 8:35。';
      expect(
        LunaDirectiveSanitizer.assistantContextText(raw),
        '早上好\n现在是早上 8:35。',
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

    test('removes adjacent or reordered pace, quote and reaction headers', () {
      const text = '那句我想认真说。\nPace yourself [pace notes].';
      for (final headers in [
        '[[PACE:B]][[QREF:2]][[REACT:🌙]]',
        '［［ react ： 🌙 ］］\r\n`【pace：ｃ】`\r\n[[QREF:2]]\r\n',
        '　［［　qref ： ２ ］ ］ ［［ REACT ： 🌙 ］ ］[[PACE:B]]',
      ]) {
        final upstream = '$headers$text';
        expect(
          LunaDirectiveSanitizer.sanitizeAssistantVisibleText(upstream),
          text,
        );
        expect(
          LunaDirectiveSanitizer.buildHistoryTurnBody(
            isUser: false,
            rawText: upstream,
            hasPhotos: false,
            hasEncodedImages: false,
            previousTurnIsSameRole: false,
          ),
          text,
        );
      }
    });

    test('hides a fullwidth recall echo from a stored assistant bubble', () {
      expect(
        LunaDirectiveSanitizer.sanitizeAssistantVisibleText(
          '补救正文\n　［［　recall ： TYPO ］ ］  ',
        ),
        '补救正文',
      );
    });

    test(
      'removes partial and malformed pace echoes without eating later prose',
      () {
        const text = '还是接着说。';
        for (final upstream in [
          '[[PACE:BC]]$text',
          '[[PACE C]]\n$text',
          '[[PACE:B]\n$text',
          '[[PACE:B ] ]\n$text',
          '[[PACE:B\n$text',
          '[[PACE:\r\nB]]$text',
          '[[PAC\n$text',
          'pace:c]]$text',
          '[[PACE:B[[REACT:🌙]]$text\n[[PA',
          '$text\n[[PACE:C]] [[REA',
        ]) {
          expect(
            LunaDirectiveSanitizer.sanitizeAssistantVisibleText(upstream),
            text,
          );
        }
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
