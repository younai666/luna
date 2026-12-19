# Luna Handoff

## Current Local Status · December 20, 2026 (JST)

- **Repository:** `D:\luna\luna-app` (`main`, locally ahead of public `Beta 0.2.0` / `v1.0.14+4024` `0b1fe54`; **not published**, no version bump, no schema change, no external deps).
- **Schema & package boundary:** `memory.sqlite3` **v26**, `private_chat.sqlite3` **v1**; public package `com.luna.luna.beta`. Never run an older binary against migrated files; preserve pre-upgrade backups (both DBs + WAL sidecars).
- **Recent local work (since `v1.0.14`):**
  - **2026-12-19 (`e3de6f4`):** SQLite v1/v26 covering/partial indexes & 4-reader pool, off-Tokio group prep, borrowed base64 streaming, Flutter startup/render caches, parallel/fingerprint-safe `tool/check.ps1` & `tool/check_bridge.py` SHA-256 stamp.
  - **2026-12-20 (HEAD):** `-2,954` net lines across Rust/Dart/FRB (12 dead FRB exports pruned + clean regen); **76 zero-dep property tests** with deterministic PRNG + shrinking covering `BUG-R01`–`R44` & `BUG-D01`–`D26` (`rust/src/property_tests/` 42 tests, `LUNA_PROP_SEED`/`LUNA_PROP_TRIALS`; `test/properties/` 34 tests); **11 Rust/Dart invariant counterexamples fixed** + **4 Android hardenings** (`LunaRestore.kt`, `LunaCallWindow.kt`, `LunaVaultAccess.kt`, `LunaVoiceBridge.kt`) & dead `"openNotificationSettings"` handler removed.
  - **Detailed logs & proofs:** [DEV_SUMMARY.md](DEV_SUMMARY.md) · [ARCHITECTURE.md](ARCHITECTURE.md) · [PERFORMANCE.md](PERFORMANCE.md) · [DIALOGUE_REVIEW.md](DIALOGUE_REVIEW.md) · audit archive `D:\luna\luna-review\current\20261220-invariants-and-slimming\`.
- **Quick start (PowerShell 7):**
  ```powershell
  cd D:\luna; . .\playground\scripts\luna-dev.ps1; cd luna-app
  .\tool\check.ps1 -Bridge          # 19/19 FRB match, 564 Rust / 356 Flutter tests, 0 warnings
  .\tool\benchmark.ps1 -Rows 20000  # storage & recall regression check
  ```
- **Open before next public release:** physical ARM devices; real speech/transcription/Bluetooth/interrupted call hardware checks; longitudinal recall & nickname-change retest after restart; full Android backup-picker restore UI; bump **both** version name and Android build code together when releasing.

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
