# Luna handoff

## Development checkpoint

The December 5, 2026 local `main` checkpoint builds on `c47d167` (memory rewrite `8abd95b` + optimization merge `fb6a911`) with the pure-local BYOK **Living Character Timeline + Detached Uninterrupted Background Reply + Per-Role Proactive Messaging + Android Native MessagingStyle/RemoteInput** system, regenerated FRB bindings, R8 WorkManager/JNI keep rules, and the long-press text menu palette fix.

- The published [luna Alpha 0.1 baseline](releases/v1.0.1.md) is `v1.0.1` at `9ee995c` and uses Android `1.0.1+4011`. The integrated checkpoint and its validation APKs are local.
- Check `git status --short --branch` in the main checkout before resuming. All Rust (`196/196`), Flutter (`185/185`, `flutter analyze` 0 issues), and 3-ABI Android Release APK checks plus live-API Android 15 x86_64 emulator E2E passed. See the [verification record](DEV_SUMMARY.md#verification) for evidence and remaining device coverage.

## Upgrade and rollback

- Install the matching signed APK over the existing app. The Alpha 0.1 migration consolidates ordinary and archived chats per character, keeps existing image paths, and remaps colliding message IDs and quote links. Draft scopes are staged before the durable history commit. The composer restores the newest eligible draft, and older drafts remain in the local manifest under the merged conversation ID.
- The integrated build reads v1 chat snapshots and writes a v2 manifest on the next history commit. Back up `luna_core/chat_history.json`, `luna_core/chat_history.json.bak` when present, and `luna_core/chat_history_parts/` together. Both manifests can reference the same message blocks. Keep the conversation media, composer draft data, `luna_state_v1.json`, and Android Keystore bindings in the same recovery scope.
- SQLite upgrades schema v0–v5 to v6 in one transaction (`rust/src/memory/store/schema_v6.sql`). It preserves user-pinned notes, hand-edited impressions, and indexed history, and adds `role_daily_plans`, `role_live_state`, `proactive_role_state`, `background_inbox`, and `detached_jobs`. Background Rust/Kotlin execution writes only to `memory.sqlite3` (`background_inbox`), never directly to `chat_history.json`; Flutter merges and acknowledges pending inbox events atomically on cold start and `resumed`. Older auto-generated impressions are regenerated from eligible evidence. Take a coherent pre-upgrade snapshot of the app data, including `memory.sqlite3` and its WAL sidecar when present. Restore that snapshot when testing rollback to a build that expects older schemas.
- `CharacterCardDto.scene` uses `#[serde(default)]` for seamless legacy `luna_state_v1.json` upgrades; all per-role proactive toggles and enhanced keepalive default to OFF. Keep `android/app/proguard-rules.pro` rules for `com.luna.luna.LunaNativeBridge`, `androidx.room.RoomDatabase`/`WorkDatabase_Impl`, `androidx.work.ListenableWorker`, and `androidx.startup.Initializer` intact whenever R8 `isMinifyEnabled = true` is enabled.

## Build and test

- Flutter `3.47.9` / Dart `3.13.7`, Rust `1.99.0`, `flutter_rust_bridge_codegen 2.13.0`.
- Android JDK 17, SDK and Build Tools 36, NDK `28.2.13676358`, minimum API 24.

Run from `luna-app/`. On Windows, run Cargo with x64 MSVC headers/libs in environment. After changing a bridged Rust API, run `flutter_rust_bridge_codegen generate` and review both Rust and Dart bindings.

```sh
flutter pub get --enforce-lockfile
flutter analyze --no-pub
flutter test --no-pub
flutter test --no-pub tool/benchmark_chat_storage_test.dart
cargo test --locked --manifest-path rust/Cargo.toml
```

The integration regenerated `rust/src/frb_generated.rs` and `lib/src/rust/**` via `flutter_rust_bridge_codegen generate` (adding `api/proactive.dart`, `CharacterCardDto.scene`, and `generate_character_scene_draft`). To rerun the opt-in memory evaluation, set `LUNA_MEMORY_EVAL_BASE_URL`, `LUNA_MEMORY_EVAL_API_KEY`, and `LUNA_MEMORY_EVAL_MODEL` for the synthetic fixture and run this case by itself.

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

Use Phone MCP to verify: (1) `我` → `特殊 / AI主动发消息` default-OFF toggles & battery guide, (2) Persona `场景` `AI 帮写场景` + persistence, (3) sending a message and immediately going Home / swiping away from Recents (`onTaskRemoved`) with uninterrupted completion and native `MessagingStyle` notification, (4) inline `RemoteInput` quick reply + cold/warm deep-link merge, and (5) existing chat/memory page retention (`暂无新记忆可整理` after refreshing an empty role).

See the [privacy guide](PRIVACY.md) before sharing diagnostics.

## GitHub release channel

Keep the package ID and signing fingerprint in `android/github-release.properties`. Bump the app version and Android version code together, and build all three ABIs from the same tag on `main` with the same version code.

Published Alpha 0.1 uses `com.luna.luna.beta`, `versionName=1.0.1`, and `versionCode=4011`. The previous [Beta 7](https://github.com/younai666/luna/releases/tag/v1.0.1-beta.7) used `1.0.1-beta.7+4010`. Keeping the package ID and original certificate preserves the Android and in-app upgrade path.

Use the [release workflow](../.github/workflows/release.yml) or build locally with Python 3.11+, `ANDROID_HOME`, `LUNA_PUBLIC_BETA=true`, and `LUNA_COMPACT_APK=true` using the original keystore (`android/key.properties` or `LUNA_KEYSTORE_*` env vars). Set `RELEASE_TAG` to the new release tag.

```sh
python tool/prepare_github_release.py "$RELEASE_TAG" --check-version
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
flutter build apk --release --no-pub --split-per-abi --target-platform android-arm,android-arm64,android-x64
python tool/prepare_github_release.py "$RELEASE_TAG"
```

Verify all three APKs and `SHA256SUMS.txt` before publishing. Use the previous signed release in a disposable Android emulator, then install the candidate over it and check the migrated data. Publish the approved title and release notes, attach the three per-ABI APKs and checksums, and mark the release Latest. Confirm the repository home page and the public downloads after publication.

The signed release passed a Beta 7 → Alpha 0.1 in-place upgrade on an Android 15 x86_64 emulator. Phone MCP verified two legacy chats in one timeline, the original photo and pin, the draft with quote, the existing role memory, and the text and image model selections. The migrated key authenticated a text reply and a background image-generation request. See [verification](DEV_SUMMARY.md#verification) for coverage.
