# Luna developer summary

## Beta 4 refresh

`1.0.1-beta.4+4005` is the public Beta 4 refresh. `rust/src/api/provider_config.rs` contains the new immersive prompt and migrates prior factory values by exact match. The prompt asks for natural short text messages and gives the character room to finish a thought when emotion, detail, or explanation calls for it. Custom prompts and typing speed carry over. See the [release procedure](HANDOFF.md#github-release-channel).

## System map

| Area | Entry points and contracts |
| --- | --- |
| Chat and persistence | `lib/main.dart`, `lib/models/luna_chat_models.dart`, `lib/services/luna_chat_storage.dart`. The chat snapshot owns visible history, quote IDs, and media. Snapshot writes coalesce and retain a failed write for retry. Recovery preserves malformed files and refuses to overwrite an unknown schema. |
| Drafts and retry | `lib/services/luna_composer_drafts.dart` saves text, quote IDs, and retained photos per conversation and flushes on lifecycle and role switches. Saved send revisions prevent stale drafts from reappearing. Retry reuses the original user turn and rolls back provisional assistant delivery before replay. |
| Chat rendering | `lib/widgets/luna_chat_feed.dart` groups neighboring text and inserts local-date separators. Quote previews jump to their source and fall back when it has been recalled. Images open at full size with gallery save. `lib/theme/`, `lib/widgets/`, and `shaders/` own appearance and Liquid Glass. |
| Model requests | `rust/src/api/chat_completion/` assembles the role-bound prompt, streams and cancels replies, and strips internal directives before display and history. It enforces a 16 MiB combined Base64 budget. Text and media share the typing indicator. Image generation lives in `rust/src/api/image_generation.rs`. |
| Providers and secrets | `rust/src/api/provider_config.rs` scopes credential reuse to the same origin, rejects stale catalog responses, and redacts provider errors. Runtime keys use `Zeroizing` in Rust. Flutter uses `lib/services/luna_secure_vault.dart`. Android Keystore binds v3 ciphertext to its slot, reads v1/v2, and writes atomically off the UI thread. `ProviderVpnObserver.kt` reports the active VPN transport for Fake-IP DNS routing. |
| Updates and diagnostics | `rust/src/api/app_update.rs` caches release metadata with ETags and rate-limit backoff, selects ABI-matched APKs, resumes transfer, and checks SHA-256. `MainActivity.kt` verifies package, version and signing identity before opening the system installer through `FileProvider`. Global logs retain up to 240 predefined events for seven days and export without keys, payloads, or chat text. |

## Memory and search

`rust/src/memory/schema.sql` defines `role_memory`, conversation checkpoints, indexed `chat_messages`, and `observations`. SQLite FTS5 indexes archived text and observations. Notes record evidence, timestamp, importance, pin, and `active` or `superseded` state. The memory screen shows a role's core impression and note stream, with editing, pinning, refresh, and clear actions.

The debounced Observer normally leaves eight recent user turns and handles early history in six-turn blocks. A single background model call produces a summary and notes. Evidence gates note admission. Legacy migration keeps valid observations and filters obvious noise. Relative dates use the source's local calendar date when available. The Reflector consolidates notes, soft-retires stale facts, and synthesizes the impression. Conversation versions and role revisions prevent stale commits.

The reply path waits up to 120 ms for local recall and retrieves up to five relevant observations or excerpts. Explicit recall can use nearby messages in the same conversation. Local recall, device time and quote metadata are attached near the current turn to keep the character prefix reusable. Public search uses `search_grounding.rs` and `web_search.rs`, races up to three sources within 4.8 s, and deduplicates by document or post. X and Douyin queries use public indexes, and Bilibili also uses its public search page.

## Composer-only soft edge refinement

The fade starts 36 dp above the composer, and the lighter transition uses nine samples where the blur radius stays within seven texture pixels. The original 15-sample kernel returns deeper into the bar. Both filtered passes still cover the viewport. The revised overlapping-bubble appearance, expanded keyboard case, and GPU timings remain unmeasured. See [performance notes](PERFORMANCE.md).

## Audit performance comparison

The historical November 30, 2026 audit used the same synthetic inputs and x86_64 emulator on both revisions.

| Measurement | Before | After |
| --- | ---: | ---: |
| Read 20,000 chat messages, median | 1.081 s | 0.372 s |
| Write 20,000 chat messages | 36 ms | 42 ms |
| SQLite deduplication, 6,000 notes | 0.575 ms | 0.002 ms |
| x86_64 Release APK | 24,645,000 B | 24,639,880 B |
| Emulator cold start, median | ~1.37 s | ~1.37 s |

These are historical measurements. See [performance notes](PERFORMANCE.md) for packaging and fixture details.

## Verification

- Beta 4 refresh passed Flutter analysis, 95 Flutter tests, and 87 Rust tests. Two opt-in network tests were skipped. The three official APKs passed package, ABI, signature, alignment, and SHA-256 checks. Public release metadata and all three download URLs were verified.
- On Android 15 x86_64, the old Beta 4 (`4004`) found the refresh both at startup and through **Settings → Check for updates**. The in-app download opened Android's install-permission screen and system confirmation. After the in-place update to `4005`, the same two sample conversations and selected text model were present, and the immersive prompt matched the requested text exactly.
- The original Beta 4 also passed live English text and image replies, a photo quote with a reaction, and draft restoration after process restart. The current refresh smoke test covers the update and prompt migration. The default 50-turn mock memory regression covers evidence admission, time anchoring, supersession, repeated compaction, and stable prefix hashes. See [privacy notes](PRIVACY.md) before sharing diagnostics.
