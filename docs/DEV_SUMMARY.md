# Luna developer summary

Updated December 4, 2026. See the [handoff](HANDOFF.md) for toolchains, emulator setup, and release steps.

## Chat and provider contracts

- **Search.** `chat_completion/search_grounding.rs` requires query intent and a complete public entity for fast paths. `[[WEB_SEARCH:...]]` can use approved context within one search budget. Keep private text and precise addresses out of public requests. Implicit misses rejoin normal chat. Explicit misses add a no-fabrication constraint to `LUNA_CONTEXT` and keep a fallback for model failure.
- **Transport.** `protocol.rs`, `openai_stream.rs`, and `protocol/capabilities.rs` handle all three protocols. Anthropic marks the nonempty system and the penultimate message's final block when present. Confirmed optional-field rejections expire after 30 minutes and are keyed by protocol, endpoint, and model. Safe transient failures allow two cancellable retries, with `Retry-After` capped at 2 s. Business errors and partial-text streams are final.
- **Quotes and splitting.** `ai_reply_quote.rs` and `directives.rs` bind newest-first QREF targets to individual bubbles. `reply_quote.rs` carries user and assistant summaries with recalled sources redacted. `sentence_splitter.rs` may call the primary model once with a 2300 ms deadline. It slices the original text, keeps the quote on the first child, and remaps recall positions.
- **Composer and images.** `lib/main.dart` uses 330 ms/character typing and low-frequency recall. Merge-send starts at 2200 ms, with a 1500 ms typing debounce and a 6500 ms total cap. `luna_photo_picker.dart` and Android `MainActivity.kt` can split downsampled PNG/JPEG screenshots at least 3:1 into up to four 24 px-overlapping slices. Original photos have priority within four images and 16 MiB Base64. Photo quotes index the first encoded part.

Keep request-time state at `@ Depth 0` and history serialization stable across protocols. Timeline anchors use the 20-minute or local-day boundary. Preserve `DEFAULT_IMMERSIVE_PROMPT` and round-trip legacy `immersive_by_card` JSON.

## Long-term memory and storage

- SQLite v4 seeds `observed_count` from `retained_start`. The Observer normally runs every five completed turns. The separate archival path still compacts 16 turns and retains eight, with early compaction under context pressure.
- `evidence.rs` and `model.rs` validate note grounding and kinship attribution, and accept JSON surrounded by fences or prose. Keep `REMEMBER` and `FORGET` subject to explicit user intent. Revision checks reject stale background writes.
- `luna_conversation_maintenance.dart` continues observations across switches. Manual reflection in `character_memory_screen.dart` syncs pending observations first and shows stage errors. Chat storage retains atomic snapshots, revisioned drafts, and conversation-owned media.

## Composer-only soft edge refinement

Retain sample order and cached layers in `shaders/soft_scroll_edge.frag`, `luna_chat_feed.dart`, and `liquid_glass_surface.dart`. The prior comparison checked matched keyboard states. Continuous animation and hardware GPU cost remain open. See [performance evidence](PERFORMANCE.md).

## Verification

- Default suites passed on Windows with **199 Rust tests** and **153 Flutter tests**. `flutter analyze --no-pub` and `git diff --check` passed. Eight opt-in Rust network/model tests were skipped.
- Android 15 x86_64 with a loopback model fixture verified the settings removal, conditional splitting and timeout fallback, quote placement, punctuation, screenshot overlap and byte stability, memory attribution at commit, and typing-aware merging. During continuous typing, the request reached the fixture about 6.6 s after the first tap, including input and transport time.
- Real-model OCR, split quality, provider cache-hit rates, and a signed Beta upgrade on this source revision remain open. To rerun public checks, filter `cargo test --locked --manifest-path rust/Cargo.toml` with `live_routing_city_weather`, `live_routing_general_search`, or `live_free_search`, followed by `-- --ignored --nocapture --test-threads=1`. Run `live_memory_api_evaluation` with `LUNA_MEMORY_EVAL_BASE_URL`, `LUNA_MEMORY_EVAL_MODEL`, and `LUNA_MEMORY_EVAL_API_KEY` for a real-model memory check.
