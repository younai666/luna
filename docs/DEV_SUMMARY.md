# Luna developer summary

Beta 7 ships as `1.0.1-beta.7+4010` under `v1.0.1-beta.7`. See the [build and release procedure](HANDOFF.md#github-release-channel).

## System map

| Area | Entry points and contracts |
| --- | --- |
| History and drafts | `lib/main.dart`, `lib/services/luna_chat_storage.dart`, `lib/services/luna_composer_drafts.dart`. The JSON snapshot holds visible messages, send times, quote IDs, and attachment references. History decodes from bytes off the UI isolate. History and draft preloading can overlap. Reconcile the draft against the active conversation and guard failed history loads. Writes coalesce, preserve atomic recovery backups, and refuse unknown schemas. Draft revisions prevent late reads from restoring a sent draft. |
| Feed and media | `lib/widgets/luna_chat_feed.dart`, `lib/widgets/liquid_glass_input_bar.dart`, `lib/widgets/luna_photo_viewer.dart`. Preserve message-list identity for feed layout caching. Grouping, separator and quote lookups use indexes. Insets update the composer edge and feed padding. Photos and GIFs use bounded display decodes where appropriate. |
| Provider requests | `rust/src/api/chat_completion/`, `rust/src/api/provider_config.rs`, `rust/src/api/image_generation.rs`. Role-bound streaming supports OpenAI-compatible, Anthropic and Gemini protocols. Keep runtime keys scoped to the configured origin, redact diagnostics, and strip hidden directives from visible and saved replies in Rust and Dart. |
| Android and updates | `MainActivity.kt` separates Keystore work from media I/O, checks canonical media paths, and releases temporary bitmaps. `rust/src/api/app_update.rs` verifies download hosts and SHA-256; Android checks package, version, and signing identity before installation. |
| Packaging | `rust/build.rs` generates the compact reaction emoji lookup. Release builds pack Android relocations and omit unused SQLite extensions while retaining FTS5, JSON, WAL, and schema migrations. |

## Prompt and local memory

`rust/src/api/chat_completion/protocol.rs` keeps stable history turn text and local-minute anchors. A forward gap of at least 20 minutes or a local day change yields a timeline anchor. Keep request-time context after the current turn so promoting it to history preserves the serialized prefix. Echoed anchors and other internal markers are scrubbed.

`rust/src/memory/` keeps role memory and indexed evidence in SQLite v3 with FTS5. The Observer normally compacts 16 turns together and retains eight recent turns. A token-pressure path can compact sooner. Assistant-led blocks can contribute rolling context, while long-term observations require valid evidence. The Observer adds search aliases to existing indexed terms and anchors relative dates to source timestamps. The Reflector can retire verified duplicates independently of its optional impression.

Explicit remember and forget require user intent. Forgetting archives matched role observations and invalidates associated rolling context. Both sanitizers hide directive echoes. Conversation revisions and source references guard stale results after history changes. Local retrieval uses a 120 ms budget with a SQLite progress deadline and combines pinned facts, FTS matches, and source excerpts.

## Public search

`rust/src/api/chat_completion/search_grounding.rs` derives a scoped public query. `rust/src/api/web_search.rs` races bounded waves, preserves engine weights in reciprocal rank fusion, and enriches eligible short snippets. Chinese general searches start with Bing China and Baidu. Targeted sources include Bilibili, Moegirl, Wikipedia, GitHub Releases, PyPI, npm, crates.io, Frankfurter, GDELT, Reddit, and weather providers.

Search engines use an explicit host allowlist and separate public HTTP clients. Article URLs and redirects must pass public HTTPS and DNS checks. Only the derived query goes to public search services. Treat snippets as untrusted evidence and keep provider credentials scoped to their own requests.

## Composer-only soft edge refinement

`shaders/soft_scroll_edge.frag` and `luna_chat_feed.dart` use a two-pass filter with uniform checks and retained layers. The opaque strip below the composer can skip the vertical blur samples. Flat backgrounds use cached solid scrims; wallpaper compositing retains its alpha mask. `liquid_glass_surface.dart` tracks screen-space transforms and replaces the backdrop layer when uniforms change so Impeller receives the new geometry. Keep the shader thresholds and sample order when editing this path.

## Verification

- Analyzer clean, 141 Flutter tests and 159 Rust tests passed. Six opt-in network and model tests were excluded from the default suite.
- The earlier Android 15 x86_64 comparison found pixel-identical captures at 29 matched keyboard states in each theme. Continuous keyboard animation and GPU frame cost still need measurement.
- On the same Windows host, seven-run medians for loading a 20,000-message fixture fell from 455.9 to 25.5 ms for English and from 327.3 to 47.2 ms for mixed Chinese and English. These are history-read timings. See [performance verification](PERFORMANCE.md) for other workloads and emulator measurement methods.
- The prior public-source check timed out on GDELT and received HTTP 403 from Reddit. Run the opt-in public checks with `cargo test --locked --manifest-path rust/Cargo.toml live_free_search -- --ignored --nocapture --test-threads=1`. For real-model memory evaluation, configure `LUNA_MEMORY_EVAL_BASE_URL`, `LUNA_MEMORY_EVAL_MODEL`, and `LUNA_MEMORY_EVAL_API_KEY` and run the `live_memory_api_evaluation` test with `--ignored --nocapture`.
