# Luna handoff

## Current development checkpoint

Post-`9481bf9` development batch **A1–A4** on `main` in `luna-app/` (prior public baseline: **luna Alpha 0.1.6**, `v1.0.8`, Android `1.0.8+4018`). `memory.sqlite3` now advances from v18 to **v20** (`v19` adds nullable `group_messages.photo_desc`; `v20` adds `chat_groups.history_cut_position INTEGER NOT NULL DEFAULT 0`), and `private_chat.sqlite3` stays at v1. [Development summary](DEV_SUMMARY.md#a1a4-post-4018-development-checkpoint) · [Alpha 0.1.6](DEV_SUMMARY.md#alpha-016-build-4018)

- **Private chat database.** `rust/src/api/private_chat.rs` owns `luna_core/private_chat.sqlite3` at schema v1. `legacy.rs` imports V1 snapshots and V2 manifests with their blocks, then archives the legacy source after commit. `LunaPrivateChatStorage` reads catalog summaries and loads message pages on demand. `luna_chat_history.dart` commits changed rows and acknowledges a sent draft in the same transaction as its user message. `memory.sqlite3` v20 owns memory indexes and group data, and group snapshots remain in `luna_core/group_history/`.
- **Private replies, segmentation, followups & image observability.** `chat.complete_json_once` forces non-thinking mode (`ReasoningEffort::Off`) for bubble segmentation (`segmentation/llm.rs` also allows natural sentence-end breaks at `。！？；`). When LLM splitting fails or returns an oversized non-`protected` line (`>= 42` non-whitespace chars), `segmentation/mod.rs` + `layout.rs` split deterministically at external sentence/comma boundaries while keeping `quote_slot` and `recall_draft` on the first bubble. `detached_reply` (`background_inbox.rs`) surfaces `image_failed: bool` (`#[serde(default)]`) so `luna_background_sync.dart` records `LunaEvent.imageReady` / `imageFailed` instead of silently ignoring errors, and preserves `followupDelay` / `followupSustain` when syncing back into the active conversation. `luna_short_followup.dart` increases ordinary followup total budget from 30s to 60s decoupled from API latency, and `luna_update_island.dart` logs `LunaEvent.current` only on `manual == true`.
- **Group replies, director image routing, and social awareness.** `execution.rs` keeps separate prepared drafts for independent first-wave speakers. A dependent draft reads its predecessor's committed messages. `director::SYSTEM` & `Proposal` drive both speaker image permissions (`ImagePermission::Requested` / multi-speaker `image_speakers`, replacing brittle keyword tables in `images.rs`) and unmentioned `addressed_to` resolution (`addressed_card_ids`, `last_ai_speaker` protection across candidate selection and cooldowns, and bystander `user_talking_to` context in `formatter.rs`). `formatter.rs` renders deterministic historical quote attributions, Depth-0 `recent_reactions`, silence gaps, `my_last_spoke_ago`, and `away_members`; supports group `photo_desc` bidirectional photo memory, `[[STATE:...]]` -> `apply_reactive_replan`, and `[[REMEMBER:...]]` scoped to `group:<id>`; and provides graceful mid-wave interruption (`luna_group_dispatch.dart`) plus strict single-step group `[[FOLLOWUP]]` (no `sustain`, cancelled on user send, stripped on followup execution).
- **Prompt Cache & context slimming.** Group wire history uses a hysteresis cut window (`history_cut_position`: 36 KB high-water -> ~26 KB human-boundary low-water) so byte prefixes remain immutable across consecutive turns. Private vision encoding (`luna_photo_picker.dart`) keeps sent historical vision blocks stable instead of mutating prior rounds in place. OpenAI requests attach hashed `prompt_cache_key` and streaming `stream_options` gated by `protocol/capabilities.rs` 400 auto-downgrade; all three protocols parse cached/total input tokens into `LunaDiagnostics` (`缓存命中 X/Y (Z%)`). Anthropic/multimodal turns isolate trailing `LUNA_CONTEXT` blocks, private `turn_override` moves from `system` to Depth-0, static rules (`STATE`, `sticker_exchange`, `peer_exchange`, `sticker_requested`) live in static `system`, group `quote_targets` shrink to 5 × 28 chars without redundant member lists, and private `sticker_labels` inject on demand.
- **Group request queue and cadence.** `chat_completion/group.rs` allows three concurrent requests per endpoint and key digest for the director, foreground replies and proactive replies. Each model call starts its timeout after taking a permit, including calls on either side of W1 search. `luna_group_dispatch.dart` uses a 450–850 ms minimum cross-speaker gap when both replies are independent first-wave text replies of at most 24 characters in a hot turn. Other turns retain the 1200 ms floor. The director stores `hot` in the existing plan JSON and the generated Rust and Dart codecs carry it across the bridge.
- **Group feed.** The viewport survives changes to the soft-edge composition. Read `ScrollPosition` dimensions before evaluating its edge distance. Regression coverage exercises an open keyboard and repeated `@所有人` sends. The late reply and observer reaction timers belong to the current turn.
- **Card transfer and persona.** The Me page opens `luna_character_card_transfer.dart` and the Android system picker through `LunaMediaBridge`. Rust handles CCv2 export and PNG/JSON/ZIP imports in `character_transfer.rs`. Confirmed imports allocate new card IDs. Persona-only drafting uses the saved scene as reference and keeps the original point of view when polishing or regenerating.
- **Display text and overlays.** Rust's `chat_completion/directives/` supplies assistant display text for private chat, group chat and the background inbox. The same boundary cleans historical assistant output. The parser accepts old model tags and the current no-argument `RECALL` and `FOLLOWUP` forms. `LiquidGlassOverlayStyle.frosted` is the shared surface for confirmation and editing dialogs.
- **Sticker selection and bubble layout.** The director reuses explicit sticker-request detection to allow 2–3 stickers when several speakers are responding. Localized Chinese sticker tags go through the normal lookup and media gating. The group bubble budget is a prompt hint. `pace_group_bubbles` preserves authored breaks and media positions and splits exceptionally long ordinary bubbles on natural boundaries. Vision tagging can move to another configured vision card. The collection's compact label summary belongs to the dynamic `LUNA_CONTEXT` tail.
- **Local validation.** `luna-review/batch-a1-sticker-cadence-qa/` and `luna-review/batch-a2-memory-qa/` hold the Android model runs for stickers, cadence, memory and archiving. `luna-review/alpha-0.1.6-4018/` holds the signed distribution and release verification. Prior private-chat migration and card-transfer evidence remain in `luna-review/private-chat-sqlite-qa/` and `luna-review/role-transfer-qa/`.

- **Code layout.** `main.dart` wires startup. `luna_home_page.dart` and `luna_chat_screen.dart` call `LunaChatEngine` through explicit interfaces. Queueing, reply delivery, dispatch, background sync, media, history, and memory maintenance live under `lib/chat/`. Chat feed components live under `lib/widgets/chat_feed/`. The `LunaRustBridge` facade delegates to modules under `lib/services/rust_bridge/`. Rust configuration and directives are directory modules under `rust/src/api/`. Keep the public `provider_config` DTOs and entry points in `provider_config/mod.rs` for FRB generation.
- **Reply delivery.** `rust/src/api/reply_delivery.rs` and `LunaLocalCadence` derive up to two natural pauses from attention and wording. `LunaTypingRhythm` renders the absolute pause and resume timestamps. Each card owns its reply session across route changes. A send during private reply delivery commits the shortened schedule with the new user message. It keeps delivered bubbles and at most one imminent bubble. Preserve the inbox event acknowledgement and the corresponding Android notification cutoff on this path. Flutter's `_visibleReply` in `lib/chat/luna_chat_dispatch.dart` maps text, quote targets and recall boundaries.
- **Detached jobs.** Start with `LunaDetachedJobFiles`, `LunaDetachedTaskCoordinator`, and `rust/src/background_inbox.rs`. New service intents and WorkManager inputs carry the job ID. The payload and staged media live in the app-private `luna_detached_jobs` directory until cleanup. Preserve the in-process job claim and durable terminal check across `shortService` timeout handoff, bounded retries, Direct Boot vault recovery, and legacy payload decoding. Same-process supersession cancels the old request. Inbox sync acknowledges late detached replies whose user turns have been reassigned.
- **Living state and proactive delivery.** SQLite v10 stores timeline context in `character_live_states.context_json`. Structured availability, energy and lingering mood drive pacing across daily slots. Late-night chat can shift the following morning. Keep the Stage 2 unread and elapsed-time context, the commit-time user-message check, and the delivery schedule in sync when changing proactive messaging.
- **Android build.** CargoKit registers native outputs per variant and ABI set. Keep the explicit JNI rules for `LunaNativeBridge` and `ProviderVpnObserver` and the reflective WorkManager and Room entry points. The A4 checkpoint passed an Android 15 x86_64 smoke test with a live provider. The public release passed build and signing checks for all three ABIs. [A4 smoke test](DEV_SUMMARY.md#december-7-development-checkpoint) · [Release verification](DEV_SUMMARY.md#alpha-013-release-checkpoint)
- **Update checks.** `LunaHomePage` forwards `AppLifecycleState.resumed` to the same one-second scheduler that runs on entry after the startup agreement. `check_luna_update` applies a 15-minute automatic cache, a 60-second manual cache, and the GitHub rate-limit cooldown. The check client uses 8-second connect, 10-second read, and 15-second total request timeouts. [Flutter scheduler](../lib/main.dart) · [Rust update client](../rust/src/api/app_update.rs)
- **Appearance.** Open `我 → 外观 → 主页背景` and choose a color or wallpaper. Check the Luna list, Moments, Me, settings and the floating dock, then enter a private chat to check its own background. Existing installations reuse `settingsBgColor`, `settingsBgImagePath` and the Android wallpaper slot. Both speakers' message rows accept a left swipe to quote, including the space beside a short AI bubble.
- **Chat.** Edit main-chat wording in `compile_character_system_prompt` and `chat_system_with_card`. Keep card text literal, the optional turn override last, and per-turn context at the request tail. Bubble edits belong in `rust/src/api/chat_completion/segmentation/`, where quote and recall metadata travel with the text. For scene drafts, compare an untouched regeneration with a regeneration after editing the preview.
- **Memory.** New self-contained observations retain message refs and grounded evidence, including a quoted question when a short answer needs context. `memories.self_contained` preserves the legacy display format for old records. Group observations read stored mention metadata to route directed requests to the addressed cards. Clearing a pinned chat retains its pin and allocates a new conversation ID before retiring the old index. Keep message IDs distinct during history load, merge and inbox delivery.
- **Group context.** Foreground and proactive requests use the same `retained_position` window and `recent_threads`. The group observer advances the start in blocks once the active history reaches 84 rows or 30,000 bytes. It aims to retain about 44 rows and aligns the cut to a user message or a quiet gap. One grounded paragraph with new evidence can advance a single-topic archive. Keep the shared recap in the Depth 0 request tail and durable lore scoped to recurring topics. Flutter `storage::page` still reads the complete timeline.
- **Providers.** User-configured text and image endpoints accept HTTP, LAN or VPN hostnames and an empty key. Check model listing and chat against the intended local provider. Public web lookup retains its own address restrictions.

## 全局界面与动效约束

- **动态颜色。** 通过 [LunaTheme 与 LunaColors](../lib/theme/luna_theme.dart) 和 [LunaAppearance](../lib/theme/luna_appearance.dart) 读取强调色、玻璃前景与表面配色。发送箭头、选中标记和操作反馈随当前强调色变化。实色上用 `LunaColors.onFill` 保证图标可读。每次改动都检查暖象牙、纯黑 OLED、自定义壁纸和自定义强调色。
- **图标。** 在 [luna_icons.dart](../lib/widgets/luna_icons.dart) 复用或绘制粗圆、可爱、极简的 Luna 图标。描边端点和转角圆润，比例饱满克制，保持光学居中及一致的点击区域。避免默认尖锐细线图标。打字栏的语音声波和表情／键盘切换使用主题前景色。
- **零噪音 UI。** 保留操作名称、必要状态和无障碍语义。省去小字说明、引导副标题、提示条和装饰性文案。可读的边界反馈放在触发处，以简短提示呈现。
- **双向流体动效。** 优先复用 [LunaGlassMotion](../lib/widgets/luna_glass_motion.dart)、[Liquid Glass 表面](../lib/widgets/liquid_glass_surface.dart) 和 [LunaGlassPageRoute](../lib/widgets/luna_page_route.dart)。进出使用同一锚点，展开与回收连续缓动，中途反向从当前位置与速度继续。关闭时保留可见内容直到动画结束，同时关闭点击与语义。避免瞬切、布局跳动和持续重绘，遵循系统减少动态效果设置。验收时检查快速连点、返回、键盘互切和中途反向，观察列表与玻璃表面是否同步。

文本模型和生图模型共用一个「选择模型」入口。展开的列表可选择和移除模型，生图列表还保留手动添加。联网获取与连接测试仍使用角色自己的模型配置。[共用组件](../lib/screens/model_config_controls.dart)

## Batch S2 表情包

- 打字栏只访问个人库，「我 → 表情集」只访问 AI 库。SQLite v12 将 S1 数据归入个人库，按库内 SHA-256 去重，各限 200 张。AI 原图位于 `filesDir/luna_stickers/ai/`。历史原图和首帧归档在 `filesDir/luna_chat_media/`，清空聊天及删除库条目各自只清理所属文件。AI 库删除同时清理全文索引和角色口袋。
- AI 导入进入单工打标队列，个人库在真实发送后才懒打标。经过打标的内容用 `[表情包: …]` 作聊天语境。历史索引通过独立关联表保存内容哈希。记忆观察、回查索引和网页检索跳过配字，避免把图片内容当事实或外部搜索线索。
- 系统提示只在 AI 库可检索时添加固定的简短规则。单轮斗图信号留在 Depth-0 `LUNA_CONTEXT`。Rust 清洗 `[[STICKER:…]]` 并从本地语义索引选图。排除风格和冷却限制先于权重，选图接口预留群级排除 ID。前台与 Android 后台回复共用原有图文顺序、投递时间和会话媒体归档。
- Android 分享读取发送方授予的临时 URI，选择库后共用图片导入流程。冷启动在进入首页后显示选择，热启动在当前页面上方显示选择。验收时保留带照片的草稿并分别检查分享取消、两个保存目的地和回到聊天后的草稿状态。

## Batch G1 群聊底座

- SQLite v13 的群名、公告、成员与消息由 Rust 管理。Flutter 群消息快照独立存于 `luna_core/group_history/`，群媒体存于 `luna_group_media/<groupId>/`。删角色卡会移出群成员，历史行保留原发送者名称和媒体。清空群记录只清这个群的消息、快照和媒体。[群聊 Schema](../rust/src/memory/store/groups.sql)
- `LunaGroupBridge` 先提交带稳定消息 ID 的用户消息。照片按消息 ID 归档。重启从 SQLite 和群快照恢复消息，并通过 `loadActivePlan` 恢复仍有待处理成员的当前排片。[Flutter 桥接](../lib/services/rust_bridge/luna_group_bridge.dart)
- 导演请求用本地候选名单，关闭深度推理并设 160 输出 Token 和 4.5 秒超时；角色回复沿用该角色的文本配置。角色作息使用当天已缓存状态。时钟、作息、意图、引用目录和表情预算只出现在每次请求的 `LUNA_CONTEXT` 尾部。群表情从 AI 库检索并使用群级预算和近期冷却。[调度](../rust/src/api/group_chat/director.rs) · [视角与缓存前缀](../rust/src/api/group_chat/formatter.rs)

## Batch G3 群聊投递

- `LunaChatEngine` 持有群会话调度。每群用自己的 `turnEpoch` 合并约 2.2 秒内的用户消息。发新消息、清空或删群时，取消旧回合的 Dart 计时器和 Rust 请求。离开群页只改变已读状态，仍然投递并更新首页预览。[应用级调度](../lib/chat/luna_group_dispatch.dart)
- Rust 为独立首波角色并发预生成草稿，Dart 按阅读和分段节奏有序落盘。接话角色以已送达的群友消息为上下文。晚回只在前台进程启动，12–35 秒窗口沿用当前回合的取消规则。围观反应在合适的 AI 气泡送达后计时，引用使用原消息 ID。[群回复执行](../rust/src/api/group_chat/execution.rs)
- 群表情检索排除最近五轮使用的表情，热聊偶尔允许跟图。发出后的表情才会进入偷图流程。按角色偏好和用图倾向更新口袋，用户表情按哈希去重归入 AI 库。[表情检索与口袋](../rust/src/stickers/selection.rs)

## Batch G4 跨聊记忆

- SQLite v14 为记忆添加来源、私密标记和经观察器核准的私聊日常摘要。已有条目按私聊来源迁移，获得可公开摘要后才参与群聊召回。引用证据按来源匹配私聊或群聊消息表。清空群记录同步重置观察水位并递增观察代数，阻止旧请求提交。删群清理群梗和关系印象，删角色清理其双向关系。[迁移](../rust/src/memory/store/group_memory.sql) · [记忆记录](../rust/src/memory/store/records.rs)
- 正常回合落盘后检查新增有效消息，通常满 10 条整理一次。离开群聊页可整理短批次。Rust 按群串行检查水位，每批最多一次文本模型请求，群任务在共享记忆并发槽内最多占一席。原话校验、参与者扇出、群梗与关系更新和水位提交在同一事务完成。群梗保留最近 12 条，方向性关系印象最长 30 字。[观察器](../rust/src/memory/group_observer.rs) · [任务调度](../rust/src/memory/jobs.rs)
- 私聊可召回已入库的群聊记忆，并带群名和近三小时实际参与的群聊近况。群聊读取本群记忆、合规的跨群日常事实和仍有有效证据的私聊日常摘要。群梗、群友印象和所有跨聊近况均进入 Depth-0 `LUNA_CONTEXT`，由静态前缀字节测试覆盖。[分级召回](../rust/src/memory/recall/group.rs) · [群聊请求格式](../rust/src/api/group_chat/formatter.rs)

## Batch G5b 群聊主动投递

- 群主动发消息默认关闭。SQLite v16 保存群排期、未读退避和待投递波次。Android 在重启、升级和时区变化后从 Rust 恢复排程。连续三波未读后暂停，进群恢复，用户发言会作废当前波次的未投递部分。[排期与波次](../rust/src/api/group_chat/proactive.rs) · [Android 排程](../android/app/src/main/kotlin/com/luna/luna/LunaProactiveScheduler.kt)
- 群消息与 `group_proactive` 收件箱事件同事务落盘。Flutter 按事件 ID 和消息 ID 合并，已打开的群接管输入状态并抑制同群通知。通知使用独立群标识和原生深链；进入后以首条未读消息为分界。[收件箱同步](../lib/chat/luna_background_sync.dart) · [通知](../android/app/src/main/kotlin/com/luna/luna/LunaNotificationManager.kt)

## Foreground chat followups

`lib/chat/luna_short_followup.dart` keeps short followups on the open foreground chat. Preloading stays quiet until the bubble's typing window. Active editing can postpone the request within the chain budget or cancel an undelivered continuation. Leaving the page or backgrounding the app cancels the followup. Regular detached replies continue on their own schedules.

`[[FOLLOWUP]]` and `[[FOLLOWUP:sustain]]` derive a 4–8 second delay from reply attention. Numeric legacy forms keep their existing timing. For changes to this path, check an empty focused composer, typing during preload, and leaving the chat during the pause. `test/luna_chat_retry_test.dart` covers timing and interruption. The Rust directive tests cover `[[FOLLOWUP]]` before other silent tail commands. [December 5 implementation and acceptance](DEV_SUMMARY.md#december-5-foreground-chat-checkpoint)

## Alpha 0.1.1 release history

**luna Alpha 0.1.1** (`v1.0.2`, Android `1.0.2+4012`) integrates the local memory rewrite, incremental history storage, character routines, detached Android replies, per-role proactive messages, and native `MessagingStyle` and `RemoteInput`. The final UI pass moves proactive messages under a dedicated Special page, consolidates background permissions, and shares the send button with the appearance preview. [Release notes](releases/v1.0.2.md)

- The upgrade baseline is Alpha 0.1 (`v1.0.1` at `9ee995c`, Android `1.0.1+4011`). [Previous release notes](releases/v1.0.1.md)
- `v1.0.2` at `fa61fa1` includes all three signed APKs and `SHA256SUMS.txt`. [GitHub release](https://github.com/younai666/luna/releases/tag/v1.0.2)
- Check `git status --short --branch` in the main checkout before resuming. The validation record covers 196 passing Rust tests, 186 passing Flutter tests, three Android ABIs, and Android 15 emulator checks. [Verification record](DEV_SUMMARY.md#verification)

## Upgrade and rollback

- The A1–A4 batch advances `memory.sqlite3` from v18 to **v20** in one idempotent transaction (`v19` adds nullable `group_messages.photo_desc`; `v20` adds `chat_groups.history_cut_position INTEGER NOT NULL DEFAULT 0`), preserving all existing memories, group rows, and inbox queues (`InboxPayload`, `InboxEventDto`, `GroupTurnPlanDto`, and `GroupSpeakerReplyDto` additions use `#[serde(default)]` / nullable compatibility).
- Alpha 0.1.6 upgrades `memory.sqlite3` from v17 to v18 in one transaction. The migration adds `memories.self_contained`, `chat_groups.retained_position`, and `chat_groups.recent_threads` with defaults for old rows. It preserves memory origins, existing notes and group messages. Back up the v17 app data before verifying a rollback to build 4017.
- Install the matching signed APK over the existing app. The single-chat upgrade validates v1 snapshots or v2 manifests and their blocks, then imports the private conversations, messages and drafts into `luna_core/private_chat.sqlite3` in one transaction. It renames the legacy history to a `.migrated` archive after commit and retains its referenced blocks. The SQLite marker makes recovery safe if the app stops between commit and rename.
- Earlier histories can contain multiple chats for one character. Consolidation keeps their message order and media paths, remaps repeated IDs and quotes, and stages the associated drafts under the merged chat before committing the replacement. Take a coherent pre-upgrade app-data backup for rollback, including the legacy manifest, its recovery copy and blocks, composer data, media, configuration and Android Keystore bindings. A rollback to a pre-SQLite build uses that backup.
- Include `private_chat.sqlite3` and its WAL when backing up the new build. Private history and drafts use that database. Group metadata continues in `memory.sqlite3` and group snapshots and composer state keep their existing file paths.
- Alpha 0.1.1 introduced SQLite v6 for role timelines, proactive state, the background inbox and detached jobs. The Alpha 0.1.3 migration advances older databases to v10 in one transaction, adding a nullable `context_json` column to `character_live_states` while preserving pinned notes, manual impressions and indexed history. Legacy inbox, job and chat records retain their read paths. Take a coherent pre-upgrade snapshot of the app data, including `memory.sqlite3` and its WAL sidecar when present. Restore that snapshot when testing rollback to a build that expects older schemas.
- `CharacterCardDto.scene` uses `#[serde(default)]` for seamless legacy `luna_state_v1.json` upgrades; all per-role proactive toggles and enhanced keepalive default to OFF. Keep `android/app/proguard-rules.pro` rules for `com.luna.luna.LunaNativeBridge`, `androidx.room.RoomDatabase`/`WorkDatabase_Impl`, `androidx.work.ListenableWorker`, and `androidx.startup.Initializer` intact whenever R8 `isMinifyEnabled = true` is enabled.

## Build and test

- Flutter `3.47.9` / Dart `3.13.7`, Rust `1.99.0`, `flutter_rust_bridge_codegen 2.13.0`.
- Android JDK 17, SDK and Build Tools 36, NDK `28.2.13676358`, minimum API 24.

Run from `luna-app/`. On Windows, run Cargo with x64 MSVC headers/libs in environment. After changing a bridged Rust API, run `flutter_rust_bridge_codegen generate` and review both Rust and Dart bindings.

```sh
flutter pub get --enforce-lockfile
flutter analyze --no-pub
flutter test --no-pub
cargo test --locked --manifest-path rust/Cargo.toml
cargo clippy --all-targets --locked --manifest-path rust/Cargo.toml -- -D warnings
```

The integration regenerated `rust/src/frb_generated.rs` and `lib/src/rust/**` via `flutter_rust_bridge_codegen generate` for the private-chat, group-reply, image and card-transfer APIs. To rerun the opt-in memory evaluation, set `LUNA_MEMORY_EVAL_BASE_URL`, `LUNA_MEMORY_EVAL_API_KEY`, and `LUNA_MEMORY_EVAL_MODEL` for the synthetic fixture and run this case by itself.

```sh
cargo test --locked --manifest-path rust/Cargo.toml live_memory_api_evaluation -- --ignored --nocapture
```

### Local Android validation build

Use synthetic conversations on an isolated emulator. Set `LUNA_LOCAL_TEST_SIGNING=true`, `LUNA_ISOLATED_TEST=true`, and `LUNA_COMPACT_APK=true` to reproduce the three compact validation APKs for `com.luna.luna.validation`. Use `apksigner` from Android SDK Build Tools and install the x86_64 package over a validation build with the same certificate.

```sh
flutter build apk --release --no-pub --split-per-abi --target-platform android-arm,android-arm64,android-x64
apksigner verify --verbose --print-certs build/app/outputs/flutter-apk/app-x86_64-release.apk
adb -s emulator-5554 install -r build/app/outputs/flutter-apk/app-x86_64-release.apk
```

Use Mobile MCP on a validation emulator to check these flows.

1. Open `我 → 特殊 → AI主动发消息`. Check the enabled role count, default-OFF switches on a fresh profile, and the single `后台运行权限` row. Deny the battery prompt and confirm Android opens Luna's app details. Grant the exemption and confirm the row updates to `已允许` and the guide collapses on return. Change the setting back to Optimized and verify that the guide reopens.
2. Compare the appearance preview with the enabled composer send button on warm ivory and OLED black.
3. Edit a persona's `场景`, try `AI 帮写场景` with a test provider, and reopen the page to verify persistence.
4. Send a synthetic message and immediately go Home or swipe the app away from Recents. Verify the background reply, native notification, inline quick reply, and merge into the target role on notification tap.
5. Reopen the existing chat and memory pages. An empty role shows `暂无新记忆可整理` after a refresh.
6. Upgrade a legacy history fixture, then reopen the conversation list, a quoted message and a media bubble after killing the process. Check the archived manifest and stable SQLite row count.
7. Keep the keyboard open through repeated `@所有人` sends. Verify the overlapping typing capsule, interruption, and the order of text around an image. Export a PNG and ZIP from Me and reimport both through the system picker.

See the [privacy guide](PRIVACY.md) before sharing diagnostics.

## GitHub release channel

Keep the package ID and signing fingerprint in `android/github-release.properties`. Bump the app version and Android version code together, and build all three ABIs from the same tag on `main` with the same version code.

Alpha 0.1.6 uses `v1.0.8`, package `com.luna.luna.beta`, and Android `1.0.8+4018`. The updater compares the tag's version against the installed Android `versionName`. Use a higher tag and version code when issuing another build under the same release title. The three per-ABI APKs and `SHA256SUMS.txt` are release assets. Both README headers expose direct APK downloads. [GitHub release](https://github.com/younai666/luna/releases/tag/v1.0.8)

Alpha 0.1.5 used `1.0.7+4017`. The Alpha 0.1.4 builds used `1.0.5+4015` and `1.0.6+4016`. Alpha 0.1.3 used `1.0.4+4014`, Alpha 0.1.2 used `1.0.3+4013`, Alpha 0.1.1 used `1.0.2+4012`, Alpha 0.1 used `1.0.1+4011`, and Beta 7 used `1.0.1-beta.7+4010`. Keep the public package ID and original signing certificate to preserve the upgrade path. [Build 4017 release notes](releases/v1.0.7.md)

Use the [release workflow](../.github/workflows/release.yml) or build locally with Python 3.11+, `ANDROID_HOME`, `LUNA_PUBLIC_BETA=true`, and `LUNA_COMPACT_APK=true` using the original keystore (`android/key.properties` or `LUNA_KEYSTORE_*` env vars). Set `RELEASE_TAG` to the new release tag.

```sh
python tool/prepare_github_release.py "$RELEASE_TAG" --check-version
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
flutter build apk --release --no-pub --split-per-abi --target-platform android-arm,android-arm64,android-x64
python tool/prepare_github_release.py "$RELEASE_TAG"
```

Verify all three APKs and `SHA256SUMS.txt` before publishing. Use the previous signed release in a disposable Android emulator, install the candidate over it, and check the migrated data. Publish the reviewed release title and the contents of the tagged release-notes file. Attach the three per-ABI APKs and checksums before marking the release Latest. Check the repository's English and Chinese download links and the public assets after publication.

The in-app update dialog displays the GitHub release body after the first Markdown heading that contains `中文` or `更新说明`. Keep a short Chinese summary first, followed by the detailed notes. Test `我 → 检查更新` on the previous signed APK. In old builds, the GitHub rate-limit fallback can identify the APK from the public download page and checksums, while the dialog text depends on release metadata from the GitHub API.

The signed Alpha 0.1.2 APK offered and installed Alpha 0.1.3 in place on an Android 15 x86_64 emulator and reopened the Luna home page. The old dialog used its download fallback during anonymous GitHub rate limiting. A separate check confirmed that the old formatter retained the full published notes below `## 更新说明`. [Upgrade verification](DEV_SUMMARY.md#alpha-013-release-checkpoint)

The signed Alpha 0.1 APK displayed the published Chinese notes on Android 15 x86_64 and installed Alpha 0.1.1 from the update dialog. Android requested permission to install from Luna before opening its installer. The upgraded app reopened the fixture conversation with its quote and image, and the role settings still showed the saved model. [Verification record](DEV_SUMMARY.md#verification)

The earlier Beta 7 → Alpha 0.1 in-place check on Android 15 x86_64 covered two legacy chats merged into one timeline, the original photo and pin, a draft with a quote, role memory, and text and image model selections. The migrated key authenticated a text reply and a background image-generation request. [Verification record](DEV_SUMMARY.md#verification)
