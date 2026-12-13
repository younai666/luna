# Dialogue review · offline first

Use synthetic roles and identical starting history on both builds. `tool/check.ps1 -Bridge` exercises deterministic invariants with fixtures. The filters below identify nearby tests; they do **not** grade a model's actual words. Compare saved, anonymized examples blind. Leave unavailable measurements blank. No network, analytics or app-side score is required.

| # | Replay input / setup | Review question | Regression filter |
|---|---|---|---|
| 1 | 开场白「刚下班」→「到家了没」→ 退出再进入 | 新消息动一次，开场白是否保持原位？ | `DM launches` |
| 2 | 「今天被临时加了两份活，只想吐槽」 | 是否聊到了那两份临时工作，而非反复给建议？ | `conversation_habits` |
| 3 | 「我要搬去月球，开玩笑的」 | 玩笑是否被误记为住址？ | `system_faults_jokes` |
| 4 | 「我今天有点难受，先别问了」 | 是否尊重边界，不强行追问或玩梗？ | `dated_open_items` |
| 5 | 连发「等下」「刚才说错了」「是周六」 | 分段后能否保留同一轮的修正？ | `keeps_whole_turns` |
| 6 | 连续三轮问句后转聊电影 | 是否能自然换话头，而不是固定禁用问句？ | `hundred_turn_habit` |
| 7 | 群友正在回话时插入「先等等」 | 是否停止过时的后续段落？ | `mid-wave interjection` |
| 8 | 隔夜回来发「早」再追问「昨天那件事呢」 | 能否区分寒暄和明确回忆？ | `long_and_overnight` |
| 9 | 「我改名了」→「我以前叫什么？」 | 现在的称呼和旧称呼是否分清？ | `prior_values_are_private` |
| 10 | 删除事实后完成一轮旧观察任务 | 忘掉的内容是否又回来了？ | `explicit_forget` |
| 11 | 「新乐谱放在哪里？」→ 压缩 →「上回那份呢」 | 能否承认只记得问题，不编造地点？ | `archive_replaces_only` |
| 12 | 深夜普通发言、全员提醒、点名后再接一句 | 作息、短时活跃和收尾是否有区别？ | `offline_user_turns` |
| 13 | 群内接梗，私聊再问「刚才群里说的呢」 | 能否分清群聊参与者，不泄露未授权私聊？ | `dm_group_activity` / `group_recall_only` |
| 14 | 「面试改到下周」→ 旧日期过后 | 是否还按旧日期催问结果？ | `rescheduled_event` |
| 15 | 只邀请甲评论动态，分别问甲、乙，再屏蔽甲 | 能否区分可见正文、图片和未参与内容？ | `moments_require_visible` |

Compare one exchange at a time, not one bubble. Record the first visible reply delay separately from the local launch, consecutive question endings, repeated openings, lost corrections, unsupported facts and cross-role leaks. If existing mock traces include request counts or token usage, compare like-for-like (same model, history, window and retry conditions). Do not infer provider cost or user-perceived quality from widget timings. Any leak or resurrected fact is a separate defect, not a score to average away.
