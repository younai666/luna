# Luna architecture and maintenance map

Read [HANDOFF](HANDOFF.md) for the current schema and release boundary. This map names the owner of each decision; a UI callback is not a second persistence or scheduling layer.

## One message, from input to delivery

1. **Private turn.** `lib/luna_chat_engine.dart` owns sessions. `chat/luna_reply_queue.dart` merges sends and controls cancellation. `luna_chat_history.dart` pages the view; `luna_prompt_window.dart` independently reads enough history for the model. Capture the prefix together with the list **before** awaiting reading delays. Keep the quote source, recall status, turn boundary and absolute memory position even when the UI skips older pages or failed messages.
2. **Preparation.** `luna_chat_dispatch.dart` resolves media, stickers and selected quote IDs. Rust `api/chat_completion/turn_context.rs` assembles the runtime note. `window.rs` budgets each attempt after search and preserves mandatory fields. `routing.rs` chooses the search continuation. `protocol.rs` owns transport and retries; `protocol/request.rs` and `response.rs` translate provider formats. Keep semantic segmentation in `segmentation/`, separate from delivery timing. Never log provider bodies or credentials.
3. **Ownership.** Foreground delivery uses `luna_reply_delivery.dart`; Android detached work crosses `services/luna_background_bridge.dart` and `LunaBackgroundBridge.kt`. `luna_background_sync.dart` reconciles the inbox with a live turn. One owner may deliver a bubble. Check turn identity after awaits, discard unused prepared media, and do not repeat provider calls to mask a stale result.
4. **Group turn.** `services/luna_group_chats.dart` and `chat/luna_group_dispatch.dart` own UI sessions. Rust `api/group_chat/execution/turn_context.rs` merges user rows and resolves public presence; `director.rs` ranks candidates. `living_timeline.rs` and `living_timeline/group_routine.rs` combine today's permitted scene and public fallback. Only delivered speech in the same group extends attention for three minutes. Do not write a group wake-up into private plans. Normal sends and everyone mentions may get a single delayed lead; a farewell, proactive wave or system event is not such a request.
5. **Interruption.** In `execution.rs`, writer ownership is scoped to data directory and group, and drafts to turn and speaker. A user interjection invalidates the draft. Flutter decides whether a typing bubble is imminent; Rust retains only its next candidate per speaker until one graceful commit, replacement, clear or expiry. A non-graceful stale request cannot consume it. Keep the test free of additional `Arc<Activity>` references: separate bridge calls may have no overlapping caller.

## Persistent data and UI boundaries

- **Private history:** `lib/services/luna_private_chat_storage.dart` ↔ `rust/src/api/private_chat/`. Catalog, pages and prefix metadata are separate reads. Loading an older page is not a durable edit. Preserve sparse indexes, unfinished sends, cross-page quotes and per-conversation boundaries. Full reads remain necessary for some repairs and legacy migration.
- **Memory:** `rust/src/memory/{jobs,observer,group_observer,recall,store}.rs` own job coordination, observations, recall and transactions. Group recall has its own scope in `recall/group.rs`; `recall/social.rs` selects eligible Moments text for DMs only. Never advance an observation cursor past a failed batch. Summarization is not deletion; check boundaries, forgotten facts and closed items after compaction. Keep expensive background jobs off the first-bubble path.
- **Moments:** `lib/screens/moments_screen.dart` ↔ `rust/src/api/moments.rs`. First read pending is not empty. Limit posts before joining comments and reconcile the changed row after mutation. Preserve the tab subtree and Chinese localizations when modifying navigation. Flush drafts before posting; Rust commits the post and draft removal together.
- **Appearance:** `lib/widgets/luna_cute_controls.dart` remains the import surface. Its `controls/` parts own headers, settings, toast overlays, segmented controls and the persona selector. Keep controller, timer, overlay and header registration lifetimes paired. Do not add explanatory labels or new settings for internal decisions.
- **Recovery:** `lib/screens/luna_backup.dart` ↔ `rust/src/api/backup.rs` ↔ Android `LunaRestore.kt`. Validate and migrate in staging before replacement. Keep pre-upgrade snapshots of both databases and WAL sidecars. Do not test restore or downgrade on the main installation.
- **Bindings:** `flutter_rust_bridge.yaml` maps Rust `crate::api` to `lib/src/rust/` and `rust/src/frb_generated.rs`. Change Rust definitions first, regenerate with `flutter_rust_bridge_codegen generate`, review both ends and run `tool/check.ps1 -Bridge`. The check regenerates in a temporary copy using locked, cached dependencies and compares normalized line endings. It may populate `rust/target`; it does not rewrite source.

## Pick the narrowest useful check

From the repository root, use `flutter test --no-pub test/<file>.dart` or `cargo test --locked --manifest-path rust/Cargo.toml <filter>`. Rust source paths above are relative to `rust/src/`, Dart chat files to `lib/chat/`.

| Change | First regression | Additional acceptance |
| --- | --- | --- |
| DM selection, quotes, cancellation | `luna_chat_retry_test`, `luna_background_sync_test`; `api::private_chat` | Scroll while sending; recover a staged reply once |
| Group presence and interruption | `luna_group_dispatch_test`; `api::group_chat`, `living_timeline` | Night owl, all away, ping then ordinary send, interjection, second bubble rejected |
| Prompt and protocol | `api::chat_completion` | Compare mock wire prefix and continuation; never enable live tests implicitly |
| Memory, storage and Moments | `memory::`, `api::moments`, `chat_storage_test` | [Synthetic benchmark](PERFORMANCE.md); verify open/closed events and remote quotes |
| Shared controls and localization | `widget_test`, `luna_u4_secondary_test`, `luna_menu_feedback_test` | In Chinese, save nickname, restart, open populated Moments, publish text |
| Backup or schema | `api::backup`, `tool/LunaRestoreTest.kt` | Isolated encrypted export, document picker import, cold start, file and opt-in checks |

For a cross-cutting change run `tool/check.ps1 -Bridge` from PowerShell 7 with Python 3.11+, Git and the pinned toolchain. The source scan covers Git-visible files and common patterns, **not** Git history, ignored files or all secret formats. For APK validation use `tool/verify_release.ps1 <directory>` with the existing three release APKs and `SHA256SUMS.txt` matching the current manifest. This read-only check does not validate a Git tag or replace the tagged release gate. `tool/clean.ps1` only previews the three local generated paths unless explicitly applied after archiving outputs.
