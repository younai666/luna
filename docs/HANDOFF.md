# Luna handoff

## Current baseline

**luna Alpha 0.1.7** (`v1.0.9`, Android `1.0.9+4019`, `com.luna.luna.beta`). Resume from `main` in `luna-app/`. Built atop Alpha 0.1.6 (`v1.0.8+4018`) with **A1–A4**: SQLite `memory.sqlite3` **v20** (`v19` adds nullable `group_messages.photo_desc`; `v20` adds `chat_groups.history_cut_position INTEGER NOT NULL DEFAULT 0`), and `private_chat.sqlite3` at **v1**. [Development summary](DEV_SUMMARY.md) · [Alpha 0.1.7 notes](releases/v1.0.9.md)

## Architecture & core contracts

- **App & bridges.** `main.dart` wires startup, agreement gate, and `Resumed` auto-update checks (only `manual == true` logs `LunaEvent.current`). `lib/chat/` owns dispatch, queue pacing, followups, media, and inbox sync (`luna_background_sync.dart`). `LunaRustBridge` facades live in `lib/services/rust_bridge/`, delegating to `rust/src/api/`. Always run `flutter_rust_bridge_codegen generate` whenever bridged Rust signatures or DTOs change.
- **Private chat (`rust/src/api/private_chat.rs`, `chat_completion.rs`, `background_inbox.rs`).** Incremental SQLite v1 history and drafts commit atomically. `chat.complete_json_once` forces non-thinking (`ReasoningEffort::Off`) for segmentation; `segmentation/{mod,layout,llm}.rs` handles sentence-end splitting and deterministic `>= 42`-char local fallback preserving `quote_slot` & `recall_draft`. Ordinary `[[FOLLOWUP]]` uses a 60 s latency-decoupled budget (`luna_short_followup.dart`) and survives `detached_reply` sync; `InboxPayload` / `InboxEventDto` propagate `image_failed` (`#[serde(default)]`) cleanly to `LunaDiagnostics`.
- **Group chat (`rust/src/api/group_chat/`, `lib/chat/luna_group_dispatch.dart`).** Director (`director.rs`) handles `hot` cadence, unmentioned `addressed_to` (`addressed_card_ids`, `last_ai_speaker` protection, bystander `user_talking_to` POV), and semantic multi-speaker image allocation (`image_speakers`, replacing keyword lists in `images.rs`). `formatter.rs` renders deterministic historical quote summaries, Depth-0 `recent_reactions`, silence gaps, `my_last_spoke_ago`, `away_members`, and `photo_desc`; `execution.rs` parses `[[STATE]]` -> `living_timeline::apply_reactive_replan`, group-scoped `[[REMEMBER]]`, and single-step no-`sustain` `[[FOLLOWUP]]`. Mid-wave user sends let the imminent bubble land and pass `interrupted_mid_wave` cleanly to the next wave.
- **Prompt Cache & providers (`protocol.rs`, `capabilities.rs`, `luna_photo_picker.dart`).** OpenAI, Anthropic, and Gemini keep card text & static rules in `system` while isolating `turn_override`, `live_timeline`, and `LUNA_CONTEXT` in the tail (Anthropic/multimodal uses an isolated trailing block). Group wire history uses a 36 KB high / ~26 KB low hysteresis cut (`history_cut_position`), DM keeps prior vision blocks immutable, `prompt_cache_key` & `stream_options` auto-downgrade on HTTP 400 via `Feature` caching, and cached/total input tokens log as `缓存命中 X/Y (Z%)` in `LunaDiagnostics`.
- **UI & privacy.** Dynamic styling reads [LunaTheme / LunaColors](../lib/theme/luna_theme.dart) and [LunaAppearance](../lib/theme/luna_appearance.dart); custom glyphs belong in [luna_icons.dart](../lib/widgets/luna_icons.dart); animations reuse `LunaGlassMotion` / `LiquidGlassBackdrop`. Keys remain Keystore-encrypted and zeroized in Rust (`Zeroizing`); never log secrets or inject private chat into public search.

## Build, test & release

- **Toolchain.** Flutter `3.47.9` / Dart `3.13.7`, Rust `1.99.0`, `flutter_rust_bridge_codegen 2.13.0`, Android JDK 17 / SDK & Build Tools `36.0.0` / NDK `28.2.13676358` (minSdk 24). On Windows, invoke Cargo with x64 MSVC `LIB`/`INCLUDE`/`PATH`.
- **Verification gate.**
  ```sh
  RUSTFLAGS="-D warnings" cargo check --all-targets --locked --manifest-path rust/Cargo.toml
  cargo test --locked --manifest-path rust/Cargo.toml
  flutter analyze --no-pub
  flutter test --no-pub
  ```
- **Release & upgrade (`android/github-release.properties`).** Keep `applicationId=com.luna.luna.beta`, `certificateSha256=ba498116...`, and monotonic `pubspec.yaml` `versionName+versionCode` + git `v*` tags (`python tool/prepare_github_release.py "$RELEASE_TAG" --check-version`). [Publish workflow](../.github/workflows/release.yml) signs `arm64-v8a`, `armeabi-v7a`, `x86_64`, and `SHA256SUMS.txt` cleanly. In-app updates display the GitHub release body starting at the first heading matching `更新说明`/`中文`. Schema migrations (`v10`–`v20`) run in single idempotent transactions; pre-upgrade rollbacks require matching app-data snapshots including `private_chat.sqlite3`, `memory.sqlite3`, and WAL sidecars.
