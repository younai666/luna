# Luna developer summary

## Local development checkpoint

The December 1, 2026 development baseline is `fefb46c` on `main` (published as `v1.0.1-beta.5`). Commit `5fc1f0b` brings together chat delivery, directive handling, free search, local memory, appearance, the startup agreement, and the timeline. Commit `c9401ae` separates the chat gap from activity duration in the model prompt and validates OpenAI-compatible JSON completion status before delivery. Commit `b591ee0` publishes the `1.0.1-beta.5+4006` release metadata, bilingual showcase (`README.md` / `README_CN.md`), and signed Beta 5 screenshots (`docs/images/beta5/`). Commit `fefb46c` adds a rate-limit-free web/CDN fallback in `rust/src/api/app_update.rs` so update discovery stays available even when shared proxy IPs exhaust the unauthenticated GitHub REST API quota. Start with the [system map](#system-map) for implementation entry points and [verification](#verification) for the current test results.

## Public Beta 5 release

`1.0.1-beta.5+4006` is the public Beta 5 Latest Release on GitHub (`v1.0.1-beta.5`). It ships signed APKs for `arm64-v8a`, `armeabi-v7a`, and `x86_64` with `SHA256SUMS.txt`, preserving seamless in-place upgrades over Beta 4 (`1.0.1-beta.4+4005` / `1.0.0-beta.4+4004`). See the [release procedure](HANDOFF.md#github-release-channel).

## System map

| Area | Entry points and contracts |
| --- | --- |
| Chat and persistence | `lib/main.dart`, `lib/models/luna_chat_models.dart`, `lib/services/luna_chat_storage.dart`. The chat snapshot owns visible history, send times, quote IDs, and media. Before the first assistant bubble, an interjection can cancel and merge the pending send. After delivery begins, it queues behind the current reply. Snapshot writes coalesce and retain a failed write for retry. Recovery preserves malformed files and refuses to overwrite an unknown schema. |
| Drafts and retry | `lib/services/luna_composer_drafts.dart` saves text, quote IDs, and retained photos per conversation and flushes on lifecycle and role switches. Saved send revisions prevent stale drafts from reappearing. Retry reuses the original user turn and rolls back provisional assistant delivery before replay. |
| Chat rendering | `lib/widgets/luna_chat_feed.dart` groups neighboring text and inserts time separators after a 20-minute gap or a local day change. Quote previews jump to their source and fall back when it has been recalled. Images open at full size with gallery save. `lib/theme/`, `lib/widgets/`, and `shaders/` own appearance and Liquid Glass. |
| Startup and appearance | `lib/screens/startup_agreement.dart` gates entry on the locally accepted agreement version. `lib/screens/appearance_screen.dart` and `lib/widgets/luna_color_palette.dart` provide presets and custom colors for backgrounds and bubbles. The selected text model check uses the current accent. |
| Model requests | `rust/src/api/chat_completion/` assembles the role-bound prompt, streams and cancels replies, and strips internal directives before display and history. It enforces a 16 MiB combined Base64 budget. Text and media share the typing indicator. Image generation lives in `rust/src/api/image_generation.rs`. |
| Providers and secrets | `rust/src/api/provider_config.rs` scopes credential reuse to the same origin, rejects stale catalog responses, and redacts provider errors. Runtime keys use `Zeroizing` in Rust. Flutter uses `lib/services/luna_secure_vault.dart`. Android Keystore binds v3 ciphertext to its slot, reads v1/v2, and writes atomically off the UI thread. `ProviderVpnObserver.kt` reports the active VPN transport for Fake-IP DNS routing. |
| Updates and diagnostics | `rust/src/api/app_update.rs` caches release metadata with ETags and rate-limit backoff, automatically falls back to `github.com/.../releases/latest` `302` discovery + `SHA256SUMS.txt` + trusted HTTPS `HEAD` size probing when the REST API is rate-limited, selects ABI-matched APKs, resumes transfer, and checks SHA-256. `MainActivity.kt` verifies package, version and signing identity before opening the system installer through `FileProvider`. Global logs retain up to 240 predefined events for seven days and export without keys, payloads, or chat text. |

## Memory and search

`rust/src/memory/schema.sql` and `schema_v2.sql` define `role_memory`, conversation checkpoints, indexed `chat_messages`, `observations`, and role activity days. SQLite FTS5 indexes archived text and observations. Non-pinned notes can fade by active chat days and warm again on a precise recall hit. The memory screen shows the 560-character core impression, pinned and activation states, and removable recent background passages.

The debounced Observer normally leaves eight recent user turns and handles early history in six-turn blocks. Short blocks wait for more content or context pressure. A single background model call produces a summary and notes. Evidence gates note admission. Legacy migration keeps valid observations and filters obvious noise. Relative dates use the source's local calendar date when available. The Reflector consolidates notes, soft-retires stale facts, and synthesizes the impression. Conversation versions and role revisions prevent stale commits.

The reply path waits up to 120 ms for local recall and retrieves up to five relevant observations or excerpts. When the recent user text yields FTS terms, two of the five slots are reserved for dynamic matches. Explicit recall can use nearby messages in the same conversation. Public search uses `search_grounding.rs` and `web_search.rs`. It races up to three sources per wave under an eight-second search budget, then allows up to 2.5 seconds to enrich two article excerpts. Chinese queries start with Bing China and Baidu. International news uses Bing News RSS, Google News RSS, and Hacker News. Weather normalizes the locality before asking Open-Meteo for hourly data, with native three-hour `wttr.in` samples as a deadline-bounded fallback. X and Douyin queries use public indexes, and Bilibili also uses its public search page.

Run the opt-in public search acceptance and per-engine timing checks with `cargo test --locked --manifest-path rust/Cargo.toml live_free_search -- --ignored --nocapture --test-threads=1`.

## Conversation timeline

`LunaChatMessage` preserves Unix milliseconds and the local UTC offset captured at send time. Existing dated bubbles without a saved offset use the device's local zone. Undated bubbles supply no gap evidence. During request assembly `ChatTurnInput.message_times` carries each bubble's timestamp and ending UTF-8 byte offset, including the first and last bubbles of a coalesced turn.

`chat_completion/protocol.rs` adds absolute local-minute anchors to the retained provider messages after a forward gap of at least 20 minutes or a local date change. It applies the same rule to the current turn so its anchors stay stable when promoted to history. Request-time notes remain after the last user turn's text and images. `LUNA_CONTEXT.time_gap` records the preceding visible bubble time, the first user bubble time of the current send, and elapsed minutes, hours, or days. It is omitted for uninterrupted exchanges, a new conversation, missing times, and clock rollback. The existing `LOCAL_TIME` eligibility still governs the device-time snapshot. Both output sanitizers remove echoed timeline markers before delivery or saved chat text.

`rust/src/memory/store/recall.rs` builds the weighted FTS query from up to four recent user bubbles and stops at a local day change or a gap of at least three hours between adjacent user messages. A fresh explicit recall can still find older evidence by its own terms. Timeline and recall checks run during the existing request and add zero model calls.

### Pixel 9 real-provider acceptance

On December 1, 2026, the running Pixel 9 emulator in `Asia/Tokyo` used the isolated Android Debug build with `deepseek-v4.1-flash` at Low reasoning on Beichen. Timestamp fixtures set up clock boundaries in local history, and messages and retries were submitted through the app UI. The 14 scenarios produced 21 chat HTTP requests and 19 replies. Successful provider calls took 0.917–8.292 seconds with a median of 2.882 seconds. An additional request came from the existing Reflector after adding a memory note.

| Probe | Observed result |
| --- | --- |
| First turn and dense chat | The first turn received the existing `LOCAL_TIME` snapshot without a gap field. The immediate follow-up omitted both. |
| 20 minutes, one millisecond below, midnight, and rollback | Exactly 20 minutes created a gap and a minute anchor. At 19 minutes 59.999 seconds both were absent. A 20-second local-midnight crossing yielded `不到1分钟`. The backwards-clock fixture produced no gap or anchor. |
| Merged send and prefix reuse | Two UI sends sharing the merge window produced one request. In the separate minute-boundary fixture, the first bubble set the gap and the final bubble fell in a different minute. Stable serialized turn hashes matched on the next request. Provider cache-hit metrics were unavailable. |
| Time-aware recall | A nearby pronoun and a later explicit topic reference each found the active note. An overnight break inside a coalesced turn and a same-day gap over three hours each returned zero dynamic notes. Local recall took 1–4 ms in the controlled retest. The first pass also showed that the independently supplied core impression can retain the same fact after an FTS cutoff. |
| Marker echo | The raw provider reply contained a deliberately assembled synthetic time marker. The visible and persisted assistant text contained only the requested chat line. |

The model initially assigned the correct 20-minute value to the wrong pair of bubbles. After the stable guidance named both endpoints, it returned the correct interval on replay and still speculated about how long opening the letter took. A JSON reply and an SSE reply each returned HTTP 200 without a usable response. Both succeeded after manual retry. Their underlying response bodies were unavailable for diagnosis. Flutter now classifies the specific Rust stream errors as stream failures.

### Follow-up on message gaps and reply validation

The stable timeline prompt grounds activity duration in details stated in the conversation. The December 1 Pixel 9 follow-up replay answered `20分钟。` in the original letter case and left the opening duration unknown when asked without that detail. It distinguished the 20-minute chat gap from an explicit three-minute activity and the sub-minute midnight gap from two hours spent writing a report. Each of these four probes made one real provider request and delivered a reply.

The OpenAI-compatible JSON path now rejects `length`, `content_filter`, a top-level error, and empty assistant text before delivery, including with HTTP 200. Flutter records explicit length-limit and content-filter events. The existing manual retry remains available. The original JSON and SSE scenarios passed 12 complete UI and history replays across the pre-change and updated builds. One additional successful JSON API response was replayed after the probe read the history file between its two rename operations. The original two failure causes remain unconfirmed.

If the HTTP 200 failure recurs, capture the response mode, the fixed parser or app diagnostic, and the terminal reason when available. Use only structural metadata from synthetic test chats. The transport regression can run locally with `cargo test --locked --manifest-path rust/Cargo.toml http_ok_does_not_deliver_failed_or_empty_openai_json`.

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

- The December 1, 2026 Beta 5 release (`fefb46c` / `v1.0.1-beta.5`, `1.0.1-beta.5+4006`) passed Flutter static analysis, all 132 Flutter tests, and 144 Rust tests (five opt-in network tests skipped), including two new updater tests covering rate-limit web fallback discovery and untrusted redirect host rejection. All three signed per-ABI APKs (`arm64-v8a`, `armeabi-v7a`, `x86_64`) and `SHA256SUMS.txt` passed `tool/prepare_github_release.py` verification and were published and digest-verified on GitHub as the homepage Latest Release.
- The December 1, 2026 local checkpoint passed Flutter static analysis, all 131 Flutter tests, and 141 Rust tests. The five opt-in Rust network tests were skipped. The isolated Android x86_64 Release APK compiled with the regenerated Rust bridge. Regression coverage includes the 20-minute and midnight boundaries, clock rollback, merged-send timing, stable provider prefixes, FTS cutoff, and timeline echo removal.
- The December 1 follow-up passed Flutter analysis, 132 Flutter tests, 142 Rust tests with five opt-in network tests skipped, and both Android x86_64 Debug and Release builds. The new Rust transport test exercises the four HTTP 200 rejection cases and verifies one request per case.
- Earlier December 1 long-chat runs recorded 60 chat requests and six memory-maintenance requests on the real provider. Four maintenance calls were Observer compaction and two were Reflector synthesis. Those runs exercised the existing maintenance schedule before the focused timeline acceptance.
- Beta 4 refresh passed Flutter analysis, 95 Flutter tests, and 87 Rust tests. Two opt-in network tests were skipped. The three official APKs passed package, ABI, signature, alignment, and SHA-256 checks. Public release metadata and all three download URLs were verified.
- On Android 15 x86_64, the old Beta 4 (`4004`) found the refresh both at startup and through **Settings → Check for updates**. The in-app download opened Android's install-permission screen and system confirmation. After the in-place update to `4005`, the same two sample conversations and selected text model were present, and the immersive prompt matched the requested text exactly.
- The original Beta 4 also passed live English text and image replies, a photo quote with a reaction, and draft restoration after process restart. The current refresh smoke test covers the update and prompt migration. The default 50-turn mock memory regression covers evidence admission, time anchoring, supersession, repeated compaction, and stable prefix hashes. See [privacy notes](PRIVACY.md) before sharing diagnostics.
