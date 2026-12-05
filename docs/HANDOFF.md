# Luna handoff

## Current development checkpoint

December 6, 2026. Resume from local `main` in `luna-app/`. The optimization checkpoint builds on `7be0670`. The new release is [luna Alpha 0.1.2](releases/v1.0.3.md) (`v1.0.3`, Android `1.0.3+4013`). [Optimization verification](DEV_SUMMARY.md#optimization-checkpoint) · [Earlier feature changes](DEV_SUMMARY.md#december-6-development-checkpoint)

- **Reply delivery.** `rust/src/background_inbox.rs` deserializes detached turns into the chat input types. Keep the legacy defaults and quote-source aliases when editing those types. Flutter's `_visibleReply` in `lib/luna_chat_dispatch.dart` maps visible text, quotes and recall boundaries for both live replies and inbox delivery.
- **Android build.** The CargoKit Gradle script registers native outputs per variant and ABI set. Keep the explicit JNI name rules for `LunaNativeBridge` and `ProviderVpnObserver`, along with the reflective WorkManager and Room entry points. The final compact x86_64 validation APK cold-started on Android 15 and opened the role's memory page. Full Flutter regression, final ARM packages and a matched cold-start comparison remain outside this checkpoint.

- **Appearance.** Open `我 → 外观 → 主页背景` and choose a color or wallpaper. Check the Luna list, Moments, Me, settings and the floating dock, then enter a private chat to check its own background. Existing installations reuse `settingsBgColor`, `settingsBgImagePath` and the Android wallpaper slot. Both speakers' message rows accept a left swipe to quote, including the space beside a short AI bubble.
- **Chat.** Edit main-chat wording in `compile_character_system_prompt` and `chat_system_with_card`. Keep card text literal, the optional turn override last, and per-turn context at the request tail. Bubble edits belong in `rust/src/api/chat_completion/segmentation/`, where quote and recall metadata travel with the text. For scene drafts, compare an untouched regeneration with a regeneration after editing the preview.
- **Memory.** Exercise relative-date recall in a single conversation, retract an indexed message, and edit a long memory from the management page. Check both normal chat and background context after clearing or forgetting. Schema v9 is the development target. Use a copy of the pre-upgrade database for rollback testing.
- **Providers.** User-configured text and image endpoints accept HTTP, LAN or VPN hostnames and an empty key. Check model listing and chat against the intended local provider. Public web lookup retains its own address restrictions.

## Unreleased foreground chat followups

Development checkpoint, December 5, 2026. The public release baseline is Alpha 0.1.1 at `v1.0.2`. A role can now start a story or action in the same reply and continue briefly after a pause using its configured chat model. The conversation needs no additional controls, settings, or dependencies.

- Start a synthetic chat on the role's page. Ask for a story and check that the opening contains an actual event. Then explicitly ask the role to keep going. When it requests a followup, watch the header show the role name during the initial pause, then the typing indicator. Check bubble order and that the text contains no directive fragments.
- Leave the empty composer focused through a continuation. Type a draft during the pause, clear it, then repeat and send during the pause. Editing can delay delivery. Sending cancels an undelivered followup, except that a ready bubble within about 1.5 seconds of delivery can land alongside the new message.
- Leave the chat, switch roles, retry, or background the app during the pause. Each action cancels the pending countdown. An Android job already dispatched to the short service can finish its current turn. The offline proactive scheduler maintains its own quota and backoff.

The foreground timing and interruption tests live in `test/luna_chat_retry_test.dart`. For protocol coverage, delivery semantics, and the live emulator acceptance record, see [Unreleased foreground chat](DEV_SUMMARY.md#unreleased-foreground-chat).

## Alpha 0.1.1 release history

**luna Alpha 0.1.1** (`v1.0.2`, Android `1.0.2+4012`) integrates the local memory rewrite, incremental history storage, character routines, detached Android replies, per-role proactive messages, and native `MessagingStyle` and `RemoteInput`. The final UI pass moves proactive messages under a dedicated Special page, consolidates background permissions, and shares the send button with the appearance preview. [Release notes](releases/v1.0.2.md)

- The upgrade baseline is Alpha 0.1 (`v1.0.1` at `9ee995c`, Android `1.0.1+4011`). [Previous release notes](releases/v1.0.1.md)
- The previous release, `v1.0.2` at `fa61fa1`, includes all three signed APKs and `SHA256SUMS.txt`. [GitHub release](https://github.com/younai666/luna/releases/tag/v1.0.2)
- Check `git status --short --branch` in the main checkout before resuming. The validation record covers 196 passing Rust tests, 186 passing Flutter tests, three Android ABIs, and Android 15 emulator checks. [Verification record](DEV_SUMMARY.md#verification)

## Upgrade and rollback

- Install the matching signed APK over the existing app. The Alpha 0.1 migration consolidates ordinary and archived chats per character, keeps existing image paths, and remaps colliding message IDs and quote links. Draft scopes are staged before the durable history commit. The composer restores the newest eligible draft, and older drafts remain in the local manifest under the merged conversation ID.
- The integrated build reads v1 chat snapshots and writes a v2 manifest on the next history commit. Back up `luna_core/chat_history.json`, `luna_core/chat_history.json.bak` when present, and `luna_core/chat_history_parts/` together. Both manifests can reference the same message blocks. Keep the conversation media, composer draft data, `luna_state_v1.json`, and Android Keystore bindings in the same recovery scope.
- Alpha 0.1.1 introduced SQLite v6 for role timelines, proactive state, the background inbox and detached jobs. The current migration in `rust/src/memory/store/migration.rs` advances older databases to v9 in one transaction, preserving pinned notes, manual impressions and indexed history. Background jobs write their delivery records to the SQLite inbox. Flutter merges and acknowledges pending records on cold start and resume. Take a coherent pre-upgrade snapshot of the app data, including `memory.sqlite3` and its WAL sidecar when present. Restore that snapshot when testing rollback to a build that expects older schemas.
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

Use Mobile MCP on a validation emulator to check these flows.

1. Open `我 → 特殊 → AI主动发消息`. Check the enabled role count, default-OFF switches on a fresh profile, and the single `后台运行权限` row. Deny the battery prompt and confirm Android opens Luna's app details. Grant the exemption and confirm the row updates to `已允许` and the guide collapses on return. Change the setting back to Optimized and verify that the guide reopens.
2. Compare the appearance preview with the enabled composer send button on warm ivory and OLED black.
3. Edit a persona's `场景`, try `AI 帮写场景` with a test provider, and reopen the page to verify persistence.
4. Send a synthetic message and immediately go Home or swipe the app away from Recents. Verify the background reply, native notification, inline quick reply, and merge into the target role on notification tap.
5. Reopen the existing chat and memory pages. An empty role shows `暂无新记忆可整理` after a refresh.

See the [privacy guide](PRIVACY.md) before sharing diagnostics.

## GitHub release channel

Keep the package ID and signing fingerprint in `android/github-release.properties`. Bump the app version and Android version code together, and build all three ABIs from the same tag on `main` with the same version code.

Alpha 0.1.2 uses `com.luna.luna.beta`, `versionName=1.0.3`, and `versionCode=4013`. Alpha 0.1.1 used `1.0.2+4012`. Alpha 0.1 used `1.0.1+4011`, and Beta 7 used `1.0.1-beta.7+4010`. Keep the public package ID and original signing certificate to preserve the Android and in-app upgrade path.

Use the [release workflow](../.github/workflows/release.yml) or build locally with Python 3.11+, `ANDROID_HOME`, `LUNA_PUBLIC_BETA=true`, and `LUNA_COMPACT_APK=true` using the original keystore (`android/key.properties` or `LUNA_KEYSTORE_*` env vars). Set `RELEASE_TAG` to the new release tag.

```sh
python tool/prepare_github_release.py "$RELEASE_TAG" --check-version
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
flutter build apk --release --no-pub --split-per-abi --target-platform android-arm,android-arm64,android-x64
python tool/prepare_github_release.py "$RELEASE_TAG"
```

Verify all three APKs and `SHA256SUMS.txt` before publishing. Use the previous signed release in a disposable Android emulator, install the candidate over it, and check the migrated data. Publish the reviewed release title and the contents of the tagged release-notes file. Attach the three per-ABI APKs and checksums before marking the release Latest. Check the repository's English and Chinese download links and the public assets after publication.

The in-app update dialog displays the GitHub release body after the first Markdown heading that contains `中文` or `更新说明`. Keep a short Chinese summary first, followed by the detailed notes. Test `我 → 检查更新` on the previous signed APK. In old builds, the GitHub rate-limit fallback can identify the APK from the public download page and checksums, while the dialog text depends on release metadata from the GitHub API.

The signed Alpha 0.1 APK displayed the published Chinese notes on Android 15 x86_64 and installed Alpha 0.1.1 from the update dialog. Android requested permission to install from Luna before opening its installer. The upgraded app reopened the fixture conversation with its quote and image, and the role settings still showed the saved model. [Verification record](DEV_SUMMARY.md#verification)

The earlier Beta 7 → Alpha 0.1 in-place check on Android 15 x86_64 covered two legacy chats merged into one timeline, the original photo and pin, a draft with a quote, role memory, and text and image model selections. The migrated key authenticated a text reply and a background image-generation request. [Verification record](DEV_SUMMARY.md#verification)
