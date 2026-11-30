# Developer guide

Luna targets Android. Flutter/Dart renders the interface and manages conversation state. Rust handles model requests, provider configuration, search, updates, context compaction, and character memory. Kotlin bridges Android Keystore, media, and package installation. GLSL implements the Liquid Glass and soft-edge material effects.

| Area | Implementation |
| --- | --- |
| Chat and session state | `lib/main.dart`, `lib/models/luna_chat_models.dart` |
| Conversation history and media | `lib/services/luna_chat_storage.dart` |
| Provider settings and secure storage | `lib/screens/customize_screen.dart`, `lib/screens/image_model_screen.dart`, `lib/services/luna_model_keys.dart`, `lib/services/luna_secure_vault.dart` |
| Provider requests, image generation, and search | `rust/src/api/provider_config.rs`, `rust/src/api/chat_completion.rs`, `rust/src/api/image_generation.rs`, `rust/src/api/web_search.rs` |
| Context and character memory | `rust/src/memory/`, `rust/src/api/character_memory.rs`, `lib/luna_conversation_maintenance.dart`, `lib/screens/character_memory_screen.dart` |
| Online updates and release verification | `rust/src/api/app_update.rs`, `lib/widgets/luna_update_island.dart`, `tool/prepare_github_release.py`, `.github/workflows/release.yml` |
| Local diagnostics | `lib/services/luna_diagnostics.dart`, `lib/screens/luna_diagnostics_screen.dart` |
| Native Android integration | `android/app/src/main/kotlin/com/luna/luna/MainActivity.kt` |
| Generated Rust bindings | `lib/src/rust/`, `rust/src/frb_generated.rs` |
| Appearance and Liquid Glass | `lib/theme/`, `lib/widgets/`, `shaders/` |
| Launcher artwork | Source artwork is in `assets/icon/`. Android packages the density-specific resources in `android/app/src/main/res/`. |

## Beta 4 developer summary

- **Immersive prompt refresh (`1.0.1-beta.4+4005`).** The default prompt asks the role to reply in natural, short text messages, with room to finish a thought when emotion, detail, or explanation calls for it. Stored factory prompts migrate by exact match. Per-role edits, empty values, and typing speeds are preserved.

- **Conversation state.** `lib/services/luna_composer_drafts.dart` saves text, quote IDs, and adopted photos using a debounced snapshot with lifecycle and conversation-switch flushes. The chat snapshot records sent draft revisions to suppress stale drafts after interrupted saves. Stable turn IDs tie retries to existing user bubbles. Partial assistant segments remain provisional until the turn completes.
- **Context and providers.** `rust/src/api/chat_completion/search_grounding.rs` separates explicit public lookups from private recall and preserves precise query subjects. The latter can pair an earlier user message with nearby corrections. The `LUNA_CONTEXT` tail carries the result and the reusable character prefix stays stable during a turn. `ProviderVpnObserver.kt` propagates Android's active VPN transport to Rust DNS routing.
- **Chat and appearance.** The feed renders local-date separators and groups neighboring text bubbles. Typing can pause and resume during delivery. The composer, text actions, palettes and soft-edge shaders were refined. The background swatches include warm ivory independently for chat and settings.
- **Verification.** `flutter analyze --no-pub` reported zero issues. All 95 Flutter tests and 87 Rust tests passed. Two opt-in Rust live tests were skipped. The three signed APKs passed manifest, ABI, certificate, ZIP alignment, and SHA-256 checks. Android 15 x86_64 accepted an in-place upgrade from the published Beta 3 APK and retained its conversation and selected text provider. The signed Beta 4 build then completed live English text and image replies, an image quote with a reaction, and quote-draft restoration after a process restart. The public screenshots came from that emulator.

## Current chat and settings

- Immersive chat defaults to segmented replies at typing speed 2. The status pill uses a cancelable typing rhythm with brief pauses. Adjacent text bubbles from the same sender group visually, while images and recall notices create a break.
- Swipe or long-press to quote. The reply preview appears above the composer, and a tap on the sent quote jumps to the source. Rust supplies quoted text or image clues to the provider and resolves valid model-selected quote slots back to user message IDs. Invalid model-selected slots fall back to plain text. Quoting a recalled message shows a short notice. Recall animates the original segment into a compact notice before the repair reply and persists across restart.
- Shared Liquid Glass text actions replace platform menus in chat and editable fields. Images open in a zoomable viewer, and both the chat image and the viewer support saving the original to the gallery. Bubble colors are restored with appearance settings.
- The updater caches GitHub Releases metadata with conditional requests and rate-limit backoff. Downloads select a compatible ABI, support pause and resume, and verify SHA-256. Android checks package name, version code, and signing certificate before opening the system installer through `FileProvider`.
- Global logs record predefined events, retain up to 240 events for seven days, and support export. Provider payloads, keys, and chat content stay out of these events.

## Conversation memory and prompt assembly

`rust/src/memory/schema.sql` defines the role impression and revision in `role_memory`, conversation bindings and checkpoints in `conversations`, text lookup in `chat_messages` and `chat_fts`, and atomic notes and lookup in `observations` and `observation_fts`. Notes carry source, timestamp, score, pin, and `active` or `superseded` state. `repeated_evidence` tracks corroborating sources. Chat JSON and media remain the source for the rendered history.

The Observer processes debounced blocks of earlier turns in one background call for summary and notes. Source evidence gates admission and legacy migration filters obvious questions, instructions, and duplicates. New notes resolve references and anchor relative dates to the message's local calendar day when the source supports it. The Reflector consolidates evidence, soft-retires stale or superseded notes, and synthesizes a role impression. Conversation versions and role revisions reject stale background writes.

The reply path retrieves up to five relevant observations or earlier excerpts. Explicit recall can use nearby messages from a bounded same-conversation window and fall back to SQLite FTS5. The foreground reply waits up to 120 ms for this context. Memory, current-turn device time, and quote metadata go near the current turn. Persona and static rules stay in the reusable prefix. Observer and Reflector calls run outside the foreground request.

## Repository audit and fixes

- Provider probes only reuse saved credentials for the same origin. Image requests inherit the text key only on the same origin. Stale model-list responses cannot overwrite changed provider state. Rust holds its runtime keys in `Zeroizing` and redacts secrets before shortening upstream errors. Flutter retains masked key labels and the selected index. Android vault format v3 binds ciphertext to its slot and reads v1/v2 files. Vault writes use unique temporary files and atomic replacement on a background executor.
- Chat snapshots recover from valid backups after preserving malformed files. Unknown schema versions block writeback. The JSON queue coalesces writes and retains a failed snapshot for retry. Deleted conversations are excluded from recovery copies. SQLite schema updates are transactional, with cancellation checks after the write lock is acquired and before commit. Recall lookup errors produce a fixed diagnostic event.
- Rust chat requests can be canceled, apply a combined 16 MiB Base64 budget, and parse DuckDuckGo Lite snippets at UTF-8 boundaries. Protocol and directive code moved into focused Rust modules. Generated bridge cleanup removed seven retired entry points and the unused Dart draft mirror. Cargo dropped `zeroize_derive` while retaining `zeroize`.
- Chat decoding stays in an isolate, and the read path reuses parsed snapshot data. Feed updates avoid rescanning unchanged lists and size static image decodes for their display crop. GIFs retain animation. APKs support compact packaging and an isolated signed test variant. Rust Release binaries remap source paths.

## Audit performance comparison

The November 30, 2026 audit compared the prior and revised code with the same synthetic inputs and x86_64 emulator.

| Measurement | Before | After |
| --- | ---: | ---: |
| Read 20,000 chat messages, median | 1.081 s | 0.372 s |
| Write 20,000 chat messages | 36 ms | 42 ms |
| SQLite deduplication query, 6,000 synthetic notes | 0.575 ms | 0.002 ms |
| x86_64 Release APK | 24,645,000 B | 24,639,880 B |
| Emulator cold start, median | about 1.37 s | about 1.37 s |

The matched chat screenshots were pixel-identical. The attachment menu differed by at most one RGB channel level. Android GPU frame times, scrolling FPS, and ARM64 device performance remain unmeasured. See [earlier performance verification](PERFORMANCE.md) for the compact versus uncompressed packaging comparison.

## Composer-only soft edge refinement

The default, shader-enabled feed now leaves an extra 16 dp of crisp text above the composer where view size permits: the soft-edge threshold is 36 dp above the bar instead of 52 dp. The lighter quintic approach blends back into the original ramp by 16 dp inside the bar, restoring the 15-sample kernel and original attenuation in the deeper glass. The first prototype used nine samples throughout the bottom; the high-radius kernel made vertical streaks behind the bar more visible, so the reduced kernel is now restricted to the light transition above the bar, where the radius is at most seven texture pixels. The original bottom fade endpoint and pure-black cutoff remain. The top threshold, 15-sample kernel, attenuation, and status-pill implementation remain unchanged.

The two `ImageFiltered` passes still cover the viewport. The 15-to-9 reduction applies only to texture lookups per eligible light-blur pixel per pass, not to whole-frame GPU time. Wallpaper mode and the non-shader fallback are unchanged.

Targeted verification: Dart analysis of the feed and signed ARM64/x86_64 Release builds passed. The first prototype was compared on the emulator with the keyboard closed and with the photo menu open; that comparison exposed the streaks. The revised build launched, but the synthetic fixture did not return the matching long reply, so the revised overlapping-bubble appearance is not visually verified. No matched expanded-keyboard result or GPU timing was collected.

## Unified Liquid Glass material & web search grounding (1.0.0 Beta 2)

- **Unified Liquid Glass across pills and tall cards**: `shaders/liquid_glass.frag` removes the height-dependent `cardBodyFactor` fill branch so tall settings/persona cards and multi-line composers retain the same translucent OLED crystal finish and optical rim sheen as single-line floating pills. `lib/screens/immersive_mode_screen.dart` and `lib/screens/persona_screen.dart` align all `LiquidGlassCard` instances to `rimIntensity: 0.60` and `frostStrength: 0.38`.
- **Resilient multi-engine web search (`rust/src/api/web_search.rs`)**: Expanded total/per-request search budgets (`9s` / `5s`), added HTTP status detection so DuckDuckGo Lite `202` anti-bot challenges trip `HardWall` circuit-breaker failover immediately, hardened `parse_yahoojp_html` (`<h3>` priority with `sw-Card Algo` / `sw-CardBase` fallback), and enforced a multi-engine quorum (`>= 4` hits across `>= 2` independent SERP engines unless direct Open-Meteo weather hits). Fixed `extract_weather_city` to use word-boundary stopword filtering so city names containing `"in"` (such as `Beijing` or `Berlin`) are preserved intact. `format_silent_search_context` now includes a `2,800`-character budget, source host labels for official-vs-secondary cross-checking, and strict grounding rules against extrapolating unmentioned versions or fixes.
- **First-turn real-time grounding & follow-up rescue (`rust/src/api/chat_completion.rs`)**: Added proactive silent pre-grounding for explicit search/verification commands (including Chinese/English cross-check phrases and bare follow-ups resolved from the prior user turn) and high-confidence live-fact queries (latest versions, patch fixes, weather, quotes, breaking news), preventing non-thinking fast models from answering with stale cutoff versions on the first turn. Fallback query cleaning strips command wrappers, stray punctuation, and verbose interrogative filler while anchoring undated freshness queries to the current calendar year. Unsearched replies that cite stale prior years on real-time queries also trigger automatic rescue grounding.
- **Public Beta packaging**: `LUNA_PUBLIC_BETA=true` keeps the `com.luna.luna.beta` application ID and Beta signing identity for seamless upgrades from Beta 1 while displaying the launcher name as **Luna**.

## Resilient silent directive parsing, history purification & post-photo cadence

- **Format-tolerant directive parsing & zero-leak scrubbing (`rust/src/api/chat_completion.rs`, `lib/services/luna_directive_sanitizer.dart`)**: `extract_silent_directives` now handles single-bracket, double-bracket, asymmetric, full-width (`【...】` / `：`), case/whitespace-drifted, and backtick-wrapped silent tags (`REACT`, `STATUS`, `WEB_SEARCH`, `GEN_IMAGE`, `GEN_GIF`) as well as nested brackets inside prompts, without disturbing normal bracketed prose such as `[微笑]`. `parse_image_directive_json` repairs common LLM JSON mistakes (missing commas between string values and keys, trailing commas, truncated objects) and never forwards raw JSON syntax as an image prompt. Any unclosed/partial directives or echoed fake media placeholders (`[用户发送了一张图片]`, `[图片]`, etc.) are scrubbed on both the Rust and Dart sides before rendering.
- **History purification & elimination of fake media placeholders (`lib/main.dart`, `rust/src/api/chat_completion.rs`, `rust/src/memory/`)**: Removed the hardcoded `[用户发送了一张图片]` history fallback that caused models to mimic placeholder text instead of invoking `[[GEN_IMAGE:...]]`. Assistant photo-only bubbles following text bubbles emit no synthetic placeholder; standalone assistant photo bubbles use natural phrasing; older user photos beyond the 4-image vision budget use unbracketed annotations. Persisted assistant history is purified before live completions, silent context compaction, and character memory ingestion.
- **Image generation pipeline polish (`rust/src/api/image_generation.rs`, `lib/main.dart`)**: Image generation runs in parallel with segmented text delivery while waiting for pre-image text segments to finish before inserting the photo bubble; merge-send intent detection inspects the coalesced user turn; `img2img` prefers recent user photos and falls back to recent assistant photos; `/images/edits` no longer misclassifies static non-GIF outputs as 2×2 GIF sprite sheets; OpenAI image fallbacks handle HTTP `422` alongside `400`; Gemini image calls retry once on transient `502`/`503`/`504`; reference images strip data-URI prefixes/whitespace; Markdown image links `![alt](https://...)` take precedence over earlier plain links.
- **Natural post-photo follow-up cadence (`ChatReplyResultDto.post_image_segments`)**: Silent `GEN_IMAGE`/`GEN_GIF` directives split visible reply text into pre-image and post-image segments (regenerated via `flutter_rust_bridge_codegen`). After a generated photo/GIF is saved and rendered, any `post_image_segments` transition the top status pill to typing and deliver naturally after a short typing delay (`650–1800 ms`, cancellable on new input/switch); if generation fails, post-image follow-ups are suppressed.

## Search grounding and reply rhythm

`rust/src/api/chat_completion/search_grounding.rs` resolves lookup intent and preserves named subjects, corrections, and reply references. `rust/src/api/web_search.rs` races up to three sources, with a 4.8-second total budget and a short evidence window. Bilibili uses its public search page. X and Douyin searches use public indexes and accept only links to the selected platform's content. Literal subjects must match the title or excerpt before ranking. Rank fusion deduplicates by document and post ID, with one vote per engine. Search evidence stays at the current turn's tail. A lookup with no usable evidence gets a brief reply without an extra model pass.

The chat system prompt starts with the conversation's bound character and keeps the same prefix on the search follow-up. `LunaTypingRhythm` uses the model's pause choice when it arrives while a reply is pending. A ready reply is delivered immediately. Text and media use the same status pill.

## Verification

The [build guide](HANDOFF.md) lists the dependency, lint, test, and build commands used by contributors and CI. Flutter widget tests cover conversation round-trip persistence and deletion, selection controls, visual interactions, and client-side directive/history sanitization. Rust tests cover model configuration, parsing, silent directive tolerance and scrubbing, post-image splitting, search routing, query cleaning, proactive/fallback grounding, image reference/URL handling, and memory isolation. The opt-in Rust live test contacts a configured provider and requires your own credentials and synthetic data.

- `flutter analyze --no-pub` reported zero issues. `flutter test --no-pub` passed 75 tests. `cargo test --locked --manifest-path rust/Cargo.toml` passed 66 tests with one opt-in live memory evaluation ignored. The 50-turn mock regression covers noisy evidence, anchored dates, supersession, repeated compaction, and static prefix hashes. Separate tests cover cancellation and restart.
- ARM64 and x86_64 Release APKs passed builds and signature verification. An isolated x86_64 emulator upgrade (`com.luna.luna.validation`) restored chat, quotes, and images. Synthetic provider checks exercised cross-origin text and image probes, active key switching and restart, and a send after network recovery.
- Earlier live photo checks on Android 15 exercised consecutive retake and resend prompts with no leaked directives or fake media placeholders.

For a device smoke test, verify launch and chat, the Android photo picker, image and GIF playback, restart recovery, and conversation cleanup on a compatible emulator or device. Testing live providers can incur charges.

Before attaching diagnostics to an issue, replace credentials, private endpoints, device identifiers, absolute paths, prompts, responses, and media with synthetic examples. See the [privacy notes](PRIVACY.md) for the data handled by each feature.
