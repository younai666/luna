import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/main.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_liquid_sidebar.dart';

import 'support/luna_test_io.dart';

class _ChatFixture {
  final calls =
      <
        ({
          String conversationId,
          List<ChatTurnInput> messages,
          Completer<ChatReplyResultDto?> result,
        })
      >[];

  Future<ChatReplyResultDto?> complete({
    required String conversationId,
    required List<ChatTurnInput> messages,
    required int retainedStart,
    required String cardId,
    required int? requestId,
    RecallHistoryDto? recallHistory,
  }) {
    final result = Completer<ChatReplyResultDto?>();
    calls.add((
      conversationId: conversationId,
      messages: messages,
      result: result,
    ));
    return result.future;
  }
}

ChatReplyResultDto _reply(
  List<String> segments, {
  int status = 200,
  String? error,
  String? reactionEmoji,
  RecallDirectiveDto? recallDirective,
}) => ChatReplyResultDto(
  ok: error == null,
  statusCode: status,
  latencyMs: 20,
  replyText: segments.join('\n'),
  segments: segments,
  postImageSegments: const [],
  reactionEmoji: reactionEmoji,
  recallDirective: recallDirective,
  memoryUnavailable: false,
  errorMessage: error ?? '',
  usedModel: 'fixture',
  reasoningEffort: ReasoningEffort.off,
);

Finder _retry(String id) => find.byKey(LunaChatFeed.retryButtonKey(id));

Future<void> _mount(WidgetTester tester, _ChatFixture fixture) async {
  await tester.runAsync(() async {
    final loading = LunaChatStorage.load();
    await tester.pumpWidget(
      MaterialApp(
        theme: buildLunaTheme(),
        home: LunaHomePage(chatCompletion: fixture.complete),
      ),
    );
    await loading;
  });
  await waitForComposer(tester);
  await tester.pumpAndSettle();
}

Future<void> _send(WidgetTester tester, String text) async {
  await tester.enterText(find.byType(TextField), text);
  await tester.pump();
  await tester.tap(find.byKey(LiquidGlassInputBar.sendButtonKey));
  await tester.pump();
}

Future<void> _lifecycle(WidgetTester tester, AppLifecycleState state) async {
  await tester.binding.defaultBinaryMessenger.handlePlatformMessage(
    SystemChannels.lifecycle.name,
    SystemChannels.lifecycle.codec.encodeMessage(state.toString()),
    (_) {},
  );
}

Future<void> _finishMotion(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(seconds: 10));
  await tester.pumpAndSettle();
}

Future<void> _flush(WidgetTester tester) async {
  bool? saved;
  unawaited(LunaChatStorage.flushPending().then((value) => saved = value));
  // Disk writes finish on an isolate, then resume in the widget test zone.
  for (var i = 0; i < 100 && saved == null; i++) {
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 10)),
    );
    await tester.pump();
  }
  expect(saved, isTrue);
}

void main() {
  testWidgets(
    'FIFO failure isolation, old-turn retry and duplicate tap guard',
    (tester) async {
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '较早的用户消息');
      await _send(tester, '随后发送的用户消息');
      expect(fixture.calls, hasLength(1));

      fixture.calls[0].result.complete(
        _reply(
          ['不可显示的上游半截或错误响应'],
          status: 429,
          error: 'provider response with private fixture marker',
        ),
      );
      await tester.pump();
      expect(_retry('msg_1'), findsOneWidget);
      expect(_retry('msg_2'), findsNothing);
      expect(find.text('不可显示的上游半截或错误响应'), findsNothing);
      expect(find.textContaining('private fixture marker'), findsNothing);
      expect(fixture.calls, hasLength(2));
      expect(fixture.calls[1].messages.single.content, '随后发送的用户消息');

      fixture.calls[1].result.complete(_reply(['第二轮已回复']));
      await _finishMotion(tester);
      expect(find.bySemanticsLabel('重试回复'), findsOneWidget);
      final staleTap = tester.widget<IconButton>(_retry('msg_1')).onPressed!;
      await tester.tap(_retry('msg_1'));
      staleTap();
      await tester.pump();
      expect(fixture.calls, hasLength(3));
      expect(fixture.calls[2].messages.single.content, '较早的用户消息');
      expect(_retry('msg_1'), findsNothing);
      expect(find.text('较早的用户消息'), findsOneWidget);
      fixture.calls[2].result.completeError(
        TimeoutException('private timeout marker'),
      );
      await _finishMotion(tester);
      expect(_retry('msg_1'), findsOneWidget);
      expect(find.textContaining('private timeout marker'), findsNothing);
      expect(find.text('第二轮已回复'), findsOneWidget);
      await tester.tap(_retry('msg_1'));
      await tester.pump();
      fixture.calls[3].result.complete(_reply([], error: '上游流式回复不完整或无法解析'));
      await _finishMotion(tester);
      expect(_retry('msg_1'), findsOneWidget);
      expect(find.textContaining('上游流式回复'), findsNothing);
      expect(
        LunaDiagnostics.entries.value.map((entry) => entry.event),
        containsAll([
          LunaEvent.chatRateLimited,
          LunaEvent.chatTimedOut,
          LunaEvent.chatStreamFailed,
        ]),
      );
    },
  );

  testWidgets(
    'accepts a standalone reaction and still rejects an empty reply',
    (tester) async {
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '晚安，只贴一个月亮吧');
      fixture.calls.single.result.complete(_reply([], reactionEmoji: '🌙'));
      await _finishMotion(tester);
      expect(
        find.byKey(LunaChatFeed.reactionBadgeKey('msg_1')),
        findsOneWidget,
      );
      expect(_retry('msg_1'), findsNothing);
      final messages = tester
          .widget<LunaChatFeed>(find.byType(LunaChatFeed))
          .messages;
      expect(messages.single.reactionEmoji, '🌙');

      await _send(tester, '现在想听你说句话');
      fixture.calls.last.result.complete(_reply([]));
      await _finishMotion(tester);
      expect(_retry('msg_2'), findsOneWidget);
    },
  );

  testWidgets('backgrounding keeps an active provider request', (tester) async {
    final fixture = _ChatFixture();
    await _mount(tester, fixture);
    await _send(tester, '切后台之前的消息');
    await _lifecycle(tester, AppLifecycleState.paused);
    fixture.calls.single.result.complete(_reply(['接上了']));
    await tester.pump();
    await _lifecycle(tester, AppLifecycleState.resumed);
    await _finishMotion(tester);

    expect(fixture.calls, hasLength(1));
    expect(_retry('msg_1'), findsNothing);
    expect(find.text('切后台之前的消息'), findsOneWidget);
    expect(find.text('接上了'), findsOneWidget);
  });

  testWidgets('a recall correction waits for its own typing time', (
    tester,
  ) async {
    final fixture = _ChatFixture();
    await _mount(tester, fixture);
    await _send(tester, '接着说');
    fixture.calls.single.result.complete(
      _reply(
        ['🏳️‍🌈重新说'],
        recallDirective: const RecallDirectiveDto(
          draft: '先说到这',
          precedingSegments: 0,
        ),
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 1999));
    expect(find.text('先说到这'), findsNothing);
    await tester.pump(const Duration(milliseconds: 1));
    expect(find.text('先说到这'), findsOneWidget);

    await tester.pump(const Duration(milliseconds: 1300));
    expect(find.text('先说到这'), findsNothing);
    expect(find.text('🏳️‍🌈重新说'), findsNothing);
    await tester.pump(const Duration(seconds: 2));
    await tester.pumpAndSettle();
    expect(find.text('🏳️‍🌈重新说'), findsOneWidget);
  });

  testWidgets(
    'detaching and restart keep the prefix and restore only the queued suffix',
    (tester) async {
      final storage = Directory.systemTemp.createTempSync('luna_chat_retry_');
      LunaChatStorage.storageDirOverride = storage.path;
      addTearDown(() {
        LunaChatStorage.resetForTest();
        storage.deleteSync(recursive: true);
      });
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '交付中断的用户消息');
      fixture.calls.single.result.complete(_reply(['已验证的前缀', '已验证且尚未投递的后缀']));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 3500));
      final prefixKey = find.byKey(LunaChatFeed.aiBubbleKey('msg_2'));
      expect(prefixKey, findsOneWidget);
      expect(find.text('已验证且尚未投递的后缀'), findsNothing);

      await _lifecycle(tester, AppLifecycleState.detached);
      await _lifecycle(tester, AppLifecycleState.resumed);
      await tester.pump();
      expect(_retry('msg_1'), findsOneWidget);
      expect(prefixKey, findsOneWidget);

      // A normal send following the interrupted turn must not receive its prefix.
      await _send(tester, '独立的新用户消息');
      expect(fixture.calls[1].messages.single.content, '独立的新用户消息');
      fixture.calls[1].result.complete(_reply(['独立的回复']));
      await _finishMotion(tester);
      await tester.tap(_retry('msg_1'));
      await tester.pump();
      expect(_retry('msg_1'), findsNothing);
      expect(fixture.calls, hasLength(2));
      await _flush(tester);

      // Restart during the pending local delivery, with the durable snapshot.
      await tester.pumpWidget(const SizedBox.shrink());
      await _mount(tester, fixture);
      expect(_retry('msg_1'), findsOneWidget);
      expect(prefixKey, findsOneWidget);
      expect(find.text('已验证且尚未投递的后缀'), findsNothing);
      await tester.tap(_retry('msg_1'));
      await tester.pump(const Duration(seconds: 8));
      await tester.pumpAndSettle();
      expect(fixture.calls, hasLength(2));
      expect(_retry('msg_1'), findsNothing);
      expect(prefixKey, findsOneWidget);
      expect(find.text('已验证的前缀'), findsOneWidget);
      expect(find.text('已验证且尚未投递的后缀'), findsOneWidget);
      expect(find.text('交付中断的用户消息'), findsOneWidget);
      expect(find.text('独立的回复'), findsOneWidget);
      await _flush(tester);
      final reload = (await tester.runAsync(LunaChatStorage.load))!;
      final segments = reload.messagesByConversation.values.single.where(
        (message) => message.id == 'msg_2' || message.id == 'msg_3',
      );
      expect(segments.map((message) => message.replyGroupId), [
        'msg_1',
        'msg_1',
      ]);
      expect(segments.every((message) => message.replyTurnId == null), isTrue);
    },
  );

  testWidgets(
    'switching chats isolates stale results and keeps one retry for a merge window',
    (tester) async {
      final immersive = LunaRustBridge.immersiveConfig.value;
      LunaRustBridge.immersiveConfig.value = ImmersiveModeConfigDto(
        enabled: true,
        boundCardId: immersive.boundCardId,
        boundCardName: immersive.boundCardName,
        mergeSendEnabled: true,
        mergeSendDelayMs: 500,
        charDelayMs: immersive.charDelayMs,
        removePunctuation: immersive.removePunctuation,
        customPrompt: immersive.customPrompt,
      );
      addTearDown(() => LunaRustBridge.immersiveConfig.value = immersive);
      final fixture = _ChatFixture();
      await _mount(tester, fixture);
      await _send(tester, '合并的第一句');
      await tester.pump(const Duration(milliseconds: 150));
      await _send(tester, '合并的第二句');
      expect(fixture.calls, isEmpty);
      await tester.pump(const Duration(milliseconds: 500));
      expect(fixture.calls.single.messages.single.content, '合并的第一句\n合并的第二句');

      await tester.tap(find.byKey(LunaHomePage.topNewChatButtonKey));
      await tester.pumpAndSettle();
      await _send(tester, '另一会话');
      await tester.pump(const Duration(milliseconds: 500));
      expect(fixture.calls, hasLength(2));
      expect(
        fixture.calls[1].conversationId,
        isNot(fixture.calls[0].conversationId),
      );
      fixture.calls[0].result.complete(_reply(['上一会话迟到的回复']));
      fixture.calls[1].result.complete(_reply(['当前会话正常回复']));
      await _finishMotion(tester);
      expect(find.text('当前会话正常回复'), findsOneWidget);
      expect(find.text('上一会话迟到的回复'), findsNothing);

      await tester.tap(find.byKey(LunaHomePage.topSidebarButtonKey));
      await tester.pumpAndSettle();
      await tester.tap(
        find.descendant(
          of: find.byKey(LunaLiquidSidebarOverlay.sidebarPanelKey),
          matching: find.text('合并的第一句'),
        ),
      );
      await tester.pumpAndSettle();
      expect(_retry('msg_1'), findsNothing);
      expect(_retry('msg_2'), findsOneWidget);
      expect(find.text('上一会话迟到的回复'), findsNothing);
      await tester.tap(_retry('msg_2'));
      await tester.pump();
      expect(fixture.calls, hasLength(3));
      expect(fixture.calls[2].conversationId, fixture.calls[0].conversationId);
      expect(fixture.calls[2].messages.single.content, '合并的第一句\n合并的第二句');
      fixture.calls[2].result.complete(_reply(['恢复合并回复']));
      await _finishMotion(tester);
      expect(find.text('恢复合并回复'), findsOneWidget);
      expect(_retry('msg_2'), findsNothing);
    },
  );
}
