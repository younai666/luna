import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_typing_rhythm.dart';
import 'package:luna/src/rust/api/chat_completion.dart';
import 'package:luna/src/rust/api/private_chat.dart';
import 'package:luna/src/rust/api/reply_delivery.dart';
import 'package:luna/widgets/luna_group_mention_controller.dart';

import 'property_harness.dart';

LunaChatMessage _genMsg(
  PropertyRandom rng, {
  required String id,
  bool allowSpecial = true,
  bool allowSnapshot = false,
  List<String>? priorIds,
}) {
  final sender = rng.nextBool() ? LunaMessageSender.user : LunaMessageSender.ai;
  final isSystem = allowSpecial && rng.nextBool(0.08);
  final recalled = allowSpecial && !isSystem && rng.nextBool(0.1);
  final hasPhoto = allowSpecial && !isSystem && !recalled && rng.nextBool(0.1);
  final hasSticker =
      allowSpecial && !isSystem && !recalled && !hasPhoto && rng.nextBool(0.08);
  final hasVoice =
      allowSpecial && !isSystem && !recalled && rng.nextBool(0.08);
  final isCall =
      allowSpecial && !isSystem && !recalled && rng.nextBool(0.06);
  final deferred =
      allowSpecial && sender == LunaMessageSender.ai && !isSystem && rng.nextBool(0.08);
  final failed =
      allowSpecial && sender == LunaMessageSender.user && !isSystem && rng.nextBool(0.1);
  final pending =
      allowSpecial && !failed && sender == LunaMessageSender.user && !isSystem && rng.nextBool(0.08);
  final replyTo =
      priorIds != null && priorIds.isNotEmpty && rng.nextBool(0.2)
          ? rng.pick(priorIds)
          : null;
  final snapshotIds =
      allowSnapshot &&
              priorIds != null &&
              priorIds.length >= 2 &&
              sender == LunaMessageSender.ai &&
              rng.nextBool(0.25)
          ? priorIds.sublist(priorIds.length - 2)
          : null;
  final text = recalled
      ? ''
      : (hasPhoto || hasSticker) && rng.nextBool(0.5)
          ? ''
          : Gen.richString(rng, 24);
  return LunaChatMessage(
    id: id,
    sender: sender,
    text: text,
    photos: hasPhoto
        ? const [LunaPickedPhoto(path: '/tmp/p.jpg', name: 'p.jpg')]
        : const [],
    sticker: hasSticker
        ? const LunaStickerAttachment(
            filePath: '/tmp/s.png',
            thumbPath: '/tmp/s.thumb.png',
            isAnimated: false,
            width: 128,
            height: 128,
          )
        : null,
    voicePath: hasVoice ? '/tmp/v.wav' : null,
    callId: isCall ? (rng.nextBool() ? id : 'call_1') : null,
    snapshotIds: snapshotIds,
    isSystemEvent: isSystem,
    senderCardId: sender == LunaMessageSender.ai ? rng.pick(const ['c1', 'c2', null]) : null,
    recall: recalled ? (text: 'old', atMs: 1000) : null,
    reactionEmoji: rng.nextBool(0.15) ? rng.pick(const ['👍', '❤️', '  ', '🥰']) : null,
    sentAtMs: rng.nextBool(0.85) ? Gen.timestampMs(rng) : null,
    replyToMessageId: replyTo,
    replyGroupId: rng.nextBool(0.2) ? 'grp_${rng.nextInt(3)}' : null,
    replyTurnId: (pending || deferred) ? 'turn_${rng.nextInt(3)}' : null,
    replyState: failed
        ? LunaReplyState.failed
        : pending
            ? LunaReplyState.pending
            : null,
    replyDeferred: deferred,
    deliveryTiming: deferred
        ? const ReplyDeliveryTiming(typingAtMs: 100, deliverAtMs: 200)
        : null,
  );
}

List<String> _applyEdit(List<LunaChatMessage> before, PrivateChatEditDto? edit) {
  if (edit == null) return before.map((m) => m.id).toList();
  final removed = edit.removedIds.toSet();
  final result = <String>[
    for (final m in before)
      if (!removed.contains(m.id)) m.id,
  ];
  for (final insertion in edit.insertions) {
    final anchor = insertion.afterId;
    final idx = anchor == null ? 0 : result.indexOf(anchor) + 1;
    expect(idx, greaterThanOrEqualTo(0));
    result.insertAll(idx, insertion.messages.map((m) => m.id));
  }
  return result;
}

void main() {
  group('Chat models, storage, cadence & mentions property tests', () {
    test('INV-D13 & INV-D14: Reply state transitions (completeReply & markReplyFailed)', () {
      checkProperty<LunaChatMessage>(
        'completeReply clears ephemeral turn fields and markReplyFailed sets durable group',
        trials: 200,
        generate: (rng, size) => _genMsg(rng, id: 'msg_$size'),
        property: (m) {
          final completed = m.copyWith(completeReply: true);
          expect(completed.replyTurnId, isNull);
          expect(completed.replyDeferred, isFalse);
          expect(completed.deliveryTiming, isNull);
          expect(completed.replyState, isNull);
          expect(completed.interjectedDuringReplyId, isNull);
          expect(completed.id, m.id);
          expect(completed.sender, m.sender);
          expect(completed.snapshotIds, m.snapshotIds);

          final failed = m.markReplyFailed();
          expect(failed.replyState, LunaReplyState.failed);
          expect(failed.replyTurnId, isNull);
          expect(failed.replyDeferred, isFalse);
          expect(failed.deliveryTiming, isNull);
          expect(failed.replyGroupId, m.replyTurnId ?? m.replyGroupId);
          if (failed.isUser) {
            expect(failed.failedReplyGroupId, failed.replyGroupId);
          } else {
            expect(failed.failedReplyGroupId, isNull);
          }
        },
      );
    });

    test('INV-D15: Perspective snapshotBefore & snapshotRows roundtrip and revocation', () {
      checkProperty<List<LunaChatMessage>>(
        'snapshotBefore picks 2..4 contiguous eligible rows and snapshotRows validates them',
        trials: 250,
        maxSize: 20,
        generate: (rng, size) {
          final len = rng.range(1, size + 2);
          return List<LunaChatMessage>.generate(
            len,
            (i) => _genMsg(rng, id: 'm_$i'),
            growable: false,
          );
        },
        property: (rows) {
          final indexById = <String, int>{
            for (var i = 0; i < rows.length; i++) rows[i].id: i,
          };
          for (var owner = 0; owner < rows.length; owner++) {
            final ids = LunaChatMessage.snapshotBefore(rows, owner);
            if (ids == null) continue;
            expect(rows[owner].isUser, isTrue);
            expect(ids.length, inInclusiveRange(2, 4));
            // Must be contiguous immediately preceding owner.
            final start = owner - ids.length;
            expect(start, greaterThanOrEqualTo(0));
            for (var k = 0; k < ids.length; k++) {
              expect(ids[k], rows[start + k].id);
            }
            // Attach to an AI reply immediately after owner and resolve.
            final aiMsg = LunaChatMessage(
              id: 'ai_snap',
              sender: LunaMessageSender.ai,
              text: 'perspective',
              snapshotIds: ids,
            );
            final extended = [...rows, aiMsg];
            final extIdx = {...indexById, aiMsg.id: rows.length};
            final resolved = aiMsg.snapshotRows(extended, extIdx, rows.length);
            expect(resolved.map((m) => m.id).toList(), ids);

            // Revoking ANY referenced row must immediately invalidate the snapshot.
            for (var k = 0; k < ids.length; k++) {
              final revoked = List<LunaChatMessage>.of(extended);
              revoked[start + k] =
                  revoked[start + k].copyWith(recall: (text: 'gone', atMs: 999));
              expect(
                aiMsg.snapshotRows(revoked, extIdx, rows.length),
                isEmpty,
                reason: 'revoking row $k did not invalidate perspective snapshot',
              );
            }
          }
        },
      );
    });

    test('INV-D16: LunaPrivateChatStorage.messageEdit exact delta reconstruction', () {
      checkProperty<(List<LunaChatMessage>, List<LunaChatMessage>)>(
        'applying messageEdit(before, after) reconstructs exact ID sequence of after',
        trials: 300,
        maxSize: 30,
        generate: (rng, size) {
          final beforeLen = rng.nextInt(size + 1);
          final before = List<LunaChatMessage>.generate(
            beforeLen,
            (i) => LunaChatMessage(
              id: 'm_$i',
              sender: i.isEven ? LunaMessageSender.user : LunaMessageSender.ai,
              text: 't_$i',
            ),
            growable: false,
          );
          final after = <LunaChatMessage>[];
          var nextNew = beforeLen;
          // Optionally prepend new rows.
          final headAdds = rng.nextInt(3);
          for (var k = 0; k < headAdds; k++) {
            after.add(LunaChatMessage(
              id: 'm_${nextNew++}',
              sender: LunaMessageSender.user,
              text: 'head_$k',
            ));
          }
          // Walk before preserving relative order: keep, mutate, delete, or insert after.
          for (final msg in before) {
            final roll = rng.nextDouble();
            if (roll < 0.2) {
              continue; // delete
            } else if (roll < 0.45) {
              after.add(msg.copyWith(text: '${msg.text}!')); // mutate (new pointer)
            } else {
              after.add(msg); // identical pointer
            }
            if (rng.nextBool(0.25)) {
              final run = rng.range(1, 3);
              for (var k = 0; k < run; k++) {
                after.add(LunaChatMessage(
                  id: 'm_${nextNew++}',
                  sender: LunaMessageSender.ai,
                  text: 'ins_$k',
                ));
              }
            }
          }
          return (before, after);
        },
        format: (v) =>
            'before=${v.$1.map((m) => m.id).toList()} after=${v.$2.map((m) => m.id).toList()}',
        property: (pair) {
          final (before, after) = pair;
          final edit = LunaPrivateChatStorage.messageEdit('c1', before, after);
          final sameIdsAndPointers = before.length == after.length &&
              [for (var i = 0; i < before.length; i++) identical(before[i], after[i])]
                  .every((e) => e);
          if (sameIdsAndPointers) {
            expect(edit, isNull);
            return;
          }
          expect(edit, isNotNull);
          final reconstructed = _applyEdit(before, edit);
          expect(reconstructed, after.map((m) => m.id).toList());

          // Every updated message must exist in both before and after with distinct pointer.
          final beforeIds = before.map((m) => m.id).toSet();
          final afterIds = after.map((m) => m.id).toSet();
          for (final u in edit!.updates) {
            expect(beforeIds.contains(u.id), isTrue);
            expect(afterIds.contains(u.id), isTrue);
          }
          for (final rid in edit.removedIds) {
            expect(beforeIds.contains(rid), isTrue);
            expect(afterIds.contains(rid), isFalse);
          }
        },
      );
    });

    test('INV-D17: consolidateByCharacterCard uniqueness, isolation & idempotence', () {
      checkProperty<LunaChatHistorySnapshot>(
        'consolidate merges to <=1 DM/card, keeps groups, yields unique IDs, and is idempotent',
        trials: 200,
        maxSize: 12,
        generate: (rng, size) {
          final convCount = rng.nextInt(size + 1);
          final convs = <LunaConversationSummary>[];
          final msgs = <String, List<LunaChatMessage>>{};
          var nextC = 1;
          for (var i = 0; i < convCount; i++) {
            final isGroup = rng.nextBool(0.2);
            final id = isGroup ? 'grp_${nextC++}' : 'chat_${nextC++}';
            final cardId = isGroup ? null : rng.pick(const ['card_a', 'card_b', '', null]);
            convs.add(LunaConversationSummary(
              id: id,
              title: 't_$id',
              characterCardId: cardId,
              groupId: isGroup ? id : null,
              isPinned: rng.nextBool(0.3),
              isArchived: rng.nextBool(0.3),
              hasUnread: rng.nextBool(0.3),
            ));
            final mCount = rng.nextInt(6);
            final list = <LunaChatMessage>[];
            final prior = <String>[];
            for (var j = 0; j < mCount; j++) {
              // Deliberately create colliding msg_0/msg_1 IDs across conversations.
              final mid = 'msg_${rng.nextInt(4)}';
              list.add(_genMsg(
                rng,
                id: mid,
                allowSpecial: true,
                allowSnapshot: false,
                priorIds: prior,
              ));
              prior.add(mid);
            }
            msgs[id] = list;
          }
          return LunaChatHistorySnapshot(
            conversations: convs,
            messagesByConversation: msgs,
            activeConversationId: convs.isEmpty ? null : rng.pick(convs).id,
            conversationSeq: rng.nextInt(5),
            messageSeq: rng.nextInt(5),
            messageIdsNormalized: false,
          );
        },
        format: (s) =>
            'convs=${s.conversations.map((c) => '${c.id}:${c.characterCardId ?? c.groupId}').toList()}',
        property: (snapshot) {
          final first = LunaChatStorage.consolidateByCharacterCard(
            snapshot,
            defaultCardId: 'card_default',
          );
          final out = first.snapshot;

          // At most one DM per character card.
          final seenCards = <String>{};
          for (final conv in out.conversations) {
            if (conv.isGroup) continue;
            final card = conv.characterCardIdOr('card_default');
            expect(seenCards.add(card), isTrue, reason: 'duplicate DM for card $card');
          }

          // Group conversations preserved untouched.
          final inGroups = snapshot.conversations.where((c) => c.isGroup).map((c) => c.id).toSet();
          final outGroups = out.conversations.where((c) => c.isGroup).map((c) => c.id).toSet();
          expect(outGroups, inGroups);

          // All message IDs inside each DM must be unique.
          for (final conv in out.conversations) {
            if (conv.isGroup) continue;
            final list = out.messagesByConversation[conv.id] ?? const [];
            final ids = list.map((m) => m.id).toSet();
            expect(ids.length, list.length, reason: 'duplicate message IDs in ${conv.id}');
          }

          // Idempotence: running again MUST report changed == false!
          final second = LunaChatStorage.consolidateByCharacterCard(
            out,
            defaultCardId: 'card_default',
          );
          expect(
            second.changed,
            isFalse,
            reason: 'consolidateByCharacterCard is not idempotent',
          );
        },
      );
    });

    test('INV-D17b: consolidateByCharacterCard preserves snapshotIds on remap', () {
      // Dedicated property hunting snapshotIds preservation during ID remapping!
      checkProperty<LunaChatHistorySnapshot>(
        '_remapMessageIds must preserve snapshotIds',
        trials: 100,
        generate: (rng, _) {
          final m1 = const LunaChatMessage(id: 'msg_1', sender: LunaMessageSender.user, text: 'hi');
          final m2 = const LunaChatMessage(id: 'msg_2', sender: LunaMessageSender.ai, text: 'yo');
          final m3 = LunaChatMessage(
            id: 'msg_1', // collides with m1 from conv 1
            sender: LunaMessageSender.ai,
            text: 'perspective',
            snapshotIds: const ['msg_1', 'msg_2'],
          );
          return LunaChatHistorySnapshot(
            conversations: const [
              LunaConversationSummary(id: 'chat_1', title: 'a', characterCardId: 'c1'),
              LunaConversationSummary(id: 'chat_2', title: 'b', characterCardId: 'c1'),
            ],
            messagesByConversation: {
              'chat_1': [m1, m2],
              'chat_2': [m3],
            },
            activeConversationId: 'chat_2',
            conversationSeq: 2,
            messageSeq: 2,
          );
        },
        property: (snapshot) {
          final res = LunaChatStorage.consolidateByCharacterCard(
            snapshot,
            defaultCardId: 'c1',
          );
          final merged = res.snapshot.messagesByConversation.values.single;
          final snapped = merged.where((m) => m.text == 'perspective').single;
          expect(
            snapped.snapshotIds,
            isNotNull,
            reason: '_remapMessageIds dropped snapshotIds when remapping duplicate ID',
          );
        },
      );
    });

    test('INV-D18: LunaLocalCadence timing monotonicity & pause caps', () {
      checkProperty<({
        List<ReplyDeliveryBubble> bubbles,
        ReplyAttention attention,
        ReplyTypingRhythm rhythm,
        int readyMs,
        int resultMs,
        int notBeforeMs,
        bool credit,
      })>(
        'delivery timing satisfies strict causal ordering and pause caps',
        trials: 300,
        maxSize: 12,
        generate: (rng, size) {
          final count = rng.range(1, size + 1);
          final bubbles = List<ReplyDeliveryBubble>.generate(
            count,
            (_) => ReplyDeliveryBubble(
              text: Gen.richString(rng, 60),
              recalled: rng.nextBool(0.2),
            ),
            growable: false,
          );
          final ready = rng.range(0, 100000);
          return (
            bubbles: bubbles,
            attention: rng.pick(ReplyAttention.values),
            rhythm: rng.pick(ReplyTypingRhythm.values),
            readyMs: ready,
            resultMs: ready + rng.range(-5000, 15000),
            notBeforeMs: ready + rng.range(-5000, 15000),
            credit: rng.nextBool(),
          );
        },
        property: (input) {
          final plan = LunaLocalCadence.plan(
            bubbles: input.bubbles,
            attention: input.attention,
            rhythm: input.rhythm,
            readyToTypeMs: input.readyMs,
            resultReadyMs: input.resultMs,
            notBeforeMs: input.notBeforeMs,
            creditRequestTime: input.credit,
          );
          expect(plan.length, input.bubbles.length);
          var pauses = 0;
          int? prevEnd;
          for (var i = 0; i < plan.length; i++) {
            final t = plan[i];
            final b = input.bubbles[i];
            expect(t.typingAtMs, lessThan(t.deliverAtMs));
            if (i == 0) {
              expect(t.typingAtMs, greaterThanOrEqualTo(input.readyMs));
              expect(t.typingAtMs, greaterThanOrEqualTo(input.resultMs));
              expect(t.deliverAtMs, greaterThanOrEqualTo(input.notBeforeMs));
            } else {
              expect(t.typingAtMs, greaterThanOrEqualTo(prevEnd!));
            }
            if (t.pauseAtMs != null) {
              pauses++;
              expect(t.resumeAtMs, isNotNull);
              expect(t.pauseAtMs!, greaterThan(t.typingAtMs));
              expect(t.resumeAtMs!, greaterThan(t.pauseAtMs!));
              expect(t.resumeAtMs!, lessThan(t.deliverAtMs));
            } else {
              expect(t.resumeAtMs, isNull);
            }
            if (b.recalled) {
              expect(t.recallUntilMs, isNotNull);
              expect(t.recallUntilMs!, greaterThan(t.deliverAtMs));
            } else {
              expect(t.recallUntilMs, isNull);
            }
            prevEnd = (t.recallUntilMs ?? t.deliverAtMs).toInt();
          }
          final maxPauses =
              input.rhythm == ReplyTypingRhythm.singlePause ? 1 : 2;
          expect(pauses, lessThanOrEqualTo(maxPauses));

          // Monotonicity of readingMs in characters and photos.
          final r0 = LunaLocalCadence.readingMs(input.attention, 0, 0);
          final r1 = LunaLocalCadence.readingMs(input.attention, 100, 0);
          final r2 = LunaLocalCadence.readingMs(input.attention, 100, 2);
          expect(r0, greaterThan(0));
          expect(r1, greaterThanOrEqualTo(r0));
          expect(r2, greaterThan(r1));
        },
      );
    });

    test('INV-D19: LunaGroupMentionController range invariants under arbitrary edits', () {
      checkProperty<List<({int op, int pos, String name, String? cardId, String insert})>>(
        'mentions remain sorted, non-overlapping, in-bounds, and formatted as @name ',
        trials: 250,
        maxSize: 25,
        generate: (rng, size) {
          final steps = rng.range(1, size + 1);
          return List.generate(steps, (_) {
            return (
              op: rng.nextInt(5), // 0=insertMention, 1=insertText, 2=deleteChar, 3=backspaceFormatter, 4=deleteRange
              pos: rng.nextInt(40),
              name: rng.pick(const ['Luna', '小满', 'Bob', '所有人', 'A_B']),
              cardId: rng.nextBool(0.2) ? null : rng.pick(const ['c1', 'c2', 'c3']),
              insert: rng.pick(const ['hi ', '你', '@', '😀', '\n', 'ok']),
            );
          });
        },
        property: (ops) {
          final ctrl = LunaGroupMentionController();
          addTearDown(ctrl.dispose);

          for (final step in ops) {
            final len = ctrl.text.length;
            final caret = len == 0 ? 0 : step.pos % (len + 1);
            switch (step.op) {
              case 0:
                // Type '@' at caret, then insert mention if query active.
                final withAt = ctrl.text.replaceRange(caret, caret, '@');
                ctrl.value = TextEditingValue(
                  text: withAt,
                  selection: TextSelection.collapsed(offset: caret + 1),
                );
                final q = ctrl.query;
                if (q != null) {
                  ctrl.insertMention(q, step.name, step.cardId);
                }
              case 1:
                ctrl.value = TextEditingValue(
                  text: ctrl.text.replaceRange(caret, caret, step.insert),
                  selection: TextSelection.collapsed(offset: caret + step.insert.length),
                );
              case 2:
                if (caret > 0) {
                  ctrl.value = TextEditingValue(
                    text: ctrl.text.replaceRange(caret - 1, caret, ''),
                    selection: TextSelection.collapsed(offset: caret - 1),
                  );
                }
              case 3:
                if (caret > 0) {
                  final before = TextEditingValue(
                    text: ctrl.text,
                    selection: TextSelection.collapsed(offset: caret),
                  );
                  final after = TextEditingValue(
                    text: ctrl.text.replaceRange(caret - 1, caret, ''),
                    selection: TextSelection.collapsed(offset: caret - 1),
                  );
                  ctrl.value = ctrl.backspaceFormatter.formatEditUpdate(before, after);
                }
              case 4:
                if (len >= 2) {
                  final a = step.pos % len;
                  final b = (a + 1 + (step.pos % (len - a))).clamp(a, len);
                  ctrl.value = TextEditingValue(
                    text: ctrl.text.replaceRange(a, b, ''),
                    selection: TextSelection.collapsed(offset: a),
                  );
                }
            }

            // Universal range invariants after EVERY single edit step!
            final text = ctrl.text;
            final mentions = ctrl.mentions;
            var prevEnd = 0;
            for (final m in mentions) {
              expect(m.start, greaterThanOrEqualTo(prevEnd));
              expect(m.end, greaterThan(m.start + 2));
              expect(m.end, lessThanOrEqualTo(text.length));
              expect(text[m.start], '@');
              expect(text[m.end - 1], ' ');
              prevEnd = m.end;
            }
            // mentionedCardIds deduplicated & excludes null; isMentionAll matches null presence.
            final cardIds = ctrl.mentionedCardIds;
            expect(cardIds.toSet().length, cardIds.length);
            expect(
              ctrl.isMentionAll,
              mentions.any((m) => m.cardId == null),
            );
          }
        },
      );
    });
  });
}
