# Luna Handoff

## Where to resume

Luna is an Android character chat app with private and group conversations, Moments, voice calls and on-device memory. Users supply their own model provider. Start with [the local development rules](../AGENTS.md). See [architecture and targeted checks](ARCHITECTURE.md) for ownership and [history](DEV_SUMMARY.md) for prior measurements.

- **Release reference** — [Beta 0.2.0](releases/v1.0.14.md), `v1.0.14` / `1.0.14+4024`, `0b1fe54`. Check `git status -sb -uall`, `git log -1` and `pubspec.yaml` for live checkout state. Matching version numbers do not establish publication.
- **Since that release** — `e3de6f4` optimized storage, recall and rendering. `03ae72a` removed unused bindings, added 76 property tests and addressed Rust, Dart and Android edge cases. PR #1 (`bedab63`) scoped explicitly selected draft API keys to the endpoint origin and distinguished missing keys from invalid keys on HTTP 401. Preserve this when editing text or image model settings.
- **Evidence** — The December 20 gate for `03ae72a` matched 19 bridge files, passed 564 Rust and 356 Flutter tests, and skipped 15 Rust tests. After merging PR #1, `ef4c593` passed `test/luna_model_key_store_test.dart` (6) and `distinguishes_missing_key_on_unauthorized` (1) offline. These focused tests cover only that change.
- **Before release** — Check the integrated tree, physical ARM devices, real speech/transcription, Bluetooth and interrupted calls, long-term recall, nickname persistence after restart and the Android backup-picker restore flow. Bump version name and Android build code together.
- **Data** — `memory.sqlite3` v26, `private_chat.sqlite3` v1, public package `com.luna.luna.beta`. Keep pre-upgrade backups of both databases and WAL sidecars. Never open migrated files with an older binary.

Further references include [performance](PERFORMANCE.md) and [dialogue review](DIALOGUE_REVIEW.md).

## Core Runtime & Data Contracts

- **Storage, transfer & backup:** Keep Moments on tab 2; encounter/theatre UI stays retired, but preserve its v26 tables and transfer ledger across upgrades and encrypted `.luna` backup/restore. Private transfer (`memory_transfer.dart` → `memory/transfer.rs`) previews locally by default, rechecks duplicates under write lock, and protects edited/pinned/corroborated notes on undo. Restore replaces data on cold start after explicit confirmation; rebind provider keys and re-opt into proactive messaging.
- **Time, schedule & continuity:** Keep elapsed time separate from scheduling (short positive gaps go only in dynamic tail; midnight & 20-min DM separator govern check-ins). In DMs, only explicit role state directives update activity—never infer from dialogue keywords, and never let personal reminders replace role schedules. Group scheduling uses `living_timeline::group_presence` read-only (busy ≠ asleep; never leak private `ChatMutation` into groups). Calls project the private schedule read-only without a writer lock; one visible call record belongs to the caller and utterances stay context, not feed bubbles.
- **Memory, pacing & delivery:** Rehearsal directions are retrievable as user quotes, not facts. Preserve authored DM pacing (`no_split` is success, never force splits). Perspective views persist source IDs only and must work on both direct and Android detached delivery (never synthesize missing messages). Keep `retained_start` monotonic and static system prefixes stable for Prompt Cache (`window.rs`). `directives/` & `group_chat/formatter.rs` strip echoes/status tags/bare markers while preserving fenced code blocks (bounded 8-pass fixpoint).
- **Private history & first send:** `LunaPrivateChatStorage.loadPage` loads 192 rows by default with absolute memory offsets; first-send entrance consumes only the committed local ID once (never infer from restored rows).
- **Privacy & billing:** Keys stay Android Keystore-encrypted and Rust-zeroized (`Zeroizing`); never log secrets, never inject private chat into web search, and **never make billable live API calls or record audio without explicit user approval**. Denial of Android call overlay permission must never terminate a call.

## Frontend Design System Redlines (U1–U4)

- **Single engine & curated import:** Import `prism_ui` **only** via `import 'package:luna/theme/luna_prism.dart' as prism;` (never raw `package:prism_ui/prism_ui.dart`). Keep `GlobalMaterialLocalizations.delegates` alongside `LunaPrismLocalizationsDelegate` (`zh_CN` editors/dialogs). Keep `_LunaCrossFadeTabSlot` mounted at scale `1.0`, and never flash `MomentsScreen` empty CTA before the first read completes.
- **100% zero-shader `standard` mode:** Default `standard` mode skips `liquid_glass.frag` and `soft_scroll_edge.frag` everywhere, using `LunaSurface` / `prism.SurfaceLevel` tonal elevation; opt-in `liquid_glass` remains intact.
- **Dual-source Monet & contrast:** Home/Settings resolve `home_wallpaper_seed` → system Monet → fallback; Chat (`LunaPageBackdrop(isChat: true)`) scopes `chat_wallpaper_seed` locally while honoring `custom_color_mask`. Direct canvas text uses `LunaBackdropStyle.pageForegroundOf(context)`; OLED pure-black neutrals stay strictly achromatic (`R == G == B`: `#000000` / `#141414` / `#1F1F1F` / `#2E2E2E`).
- **Strictly forbidden:** raw `Icons.*` / `CupertinoIcons.*` / `Icon(...)` (use `LunaGlyph` in `lib/widgets/luna_icons.dart`); wrapping `prism.PressSurface` in `LunaElasticPress`/`InkWell`; unconditional `LiquidGlass*` on new UI; `setState(() => asyncExpr)` returning a `Future`; breaking semantic test `Key`s or existing Luna physics (dock, composer handoff, swipe-to-reply, send launch).

## Build, Verification & Release

- **Pinned toolchain:** Flutter `3.47.9` / Dart `3.13.7`, Rust `1.99.0`, `flutter_rust_bridge_codegen 2.13.0`, JDK 17 / Android SDK & Build Tools `36.0.0` / NDK `28.2.13676358` (minSdk 24). Regenerate FRB bindings (`flutter_rust_bridge_codegen generate`) whenever bridged Rust signatures/DTOs change.
- **Gate:** `./tool/check.ps1 -Bridge` (offline `--locked` Rust + `--no-pub` Flutter). Run `tool/LunaRestoreTest.kt` on changes to `LunaRestore.kt`.
- **Public release:** Keep `android/github-release.properties` and external signing key unchanged; build compact split APKs (`LUNA_PUBLIC_BETA=true`, `LUNA_COMPACT_APK=true`, `--split-debug-info=<external>`), repack with Build Tools 36 `zipalign -z -P 16 4`, re-sign v2/v3 with `apksigner`, verify via `tool/verify_release.ps1` & `tool/prepare_github_release.py`, and publish 3 ABI APKs + `SHA256SUMS.txt` using `docs/releases/<tag>.md` (keep `更新说明` heading).
