# Luna handoff

## Development checkpoint

December 4, 2026. **luna Alpha 0.1** introduces the three-tab shell (`Luna` / `朋友圈` / `我`), one continuous chat per character, circular avatars, and per-character model and key settings. Chats reopen at the latest message. Returning to the list leaves a text reply or image request running. Unread chats rise within the unpinned group. Light-mode selection, composer controls, and header feedback use the updated glass styling and transitions.

- Public release title `luna Alpha 0.1`, Git tag `v1.0.1`, Android `versionName=1.0.1` and `versionCode=4011`. The previous [Beta 7](https://github.com/younai666/luna/releases/tag/v1.0.1-beta.7) used `1.0.1-beta.7+4010`. Keeping the package ID `com.luna.luna.beta` and its original certificate lets both Android and the in-app updater accept the change.
- Keep the original app installed and install the matching APK over it. The first launch consolidates ordinary and archived chats by character. It keeps messages and their original media paths and remaps colliding IDs and quotes. The composer shows the newest eligible conversation draft. Older drafts remain in the local manifest under the merged conversation ID.
- Preserve `luna_state_v1.json`, conversation media, the role memory store, and Android Keystore bindings. The startup migration stages new draft scopes alongside the old scopes before committing history. See the [developer summary](DEV_SUMMARY.md#role-scoped-models-keys-and-storage-migration) and the [public update notes](releases/v1.0.1.md).
- The SQLite memory rewrite lives under `rust/src/memory/`. The v5 migration keeps user-pinned notes, hand-edited impressions and indexed history. Auto-generated impressions from older schemas are regenerated from eligible evidence. The public Rust bridge does not need regeneration for this change. Run the ignored `live_memory_api_evaluation` in isolation with the three `LUNA_MEMORY_EVAL_*` variables to check the configured BYOK provider.
- The integrated build reads old v1 chat snapshots and writes a v2 manifest with immutable message blocks. Preserve `luna_core/chat_history.json`, its `.bak` recovery copy when present, and `luna_core/chat_history_parts/` together with the conversation media. Keep a pre-upgrade copy when testing rollback to a build that reads only v1.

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

### Local Android validation build

Use synthetic conversations on an isolated emulator (`emulator-5554` for desktop preview). Set `LUNA_LOCAL_TEST_SIGNING=true` and `LUNA_ISOLATED_TEST=true`, build the isolated x86_64 release APK (`com.luna.luna.validation`), and install over ADB:

```sh
flutter build apk --release --no-pub --target-platform android-x64
adb -s emulator-5554 install -r build/app/outputs/flutter-apk/app-release.apk
```

See the [privacy guide](PRIVACY.md) before sharing diagnostics.

## GitHub release channel

Keep the package ID and signing fingerprint in `android/github-release.properties`. Bump the app version and Android version code together, and build all three ABIs from the same tag on `main` with the same version code.

Use the [release workflow](../.github/workflows/release.yml) or build locally with Python 3.11+, `ANDROID_HOME`, `LUNA_PUBLIC_BETA=true`, and `LUNA_COMPACT_APK=true` using the original keystore (`android/key.properties` or `LUNA_KEYSTORE_*` env vars). Set `RELEASE_TAG` to the new release tag.

```sh
python tool/prepare_github_release.py "$RELEASE_TAG" --check-version
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
flutter build apk --release --no-pub --split-per-abi --target-platform android-arm,android-arm64,android-x64
python tool/prepare_github_release.py "$RELEASE_TAG"
```

Verify all three APKs and `SHA256SUMS.txt` before publishing. Use the previous signed release in a disposable Android emulator, then install the candidate over it and check the migrated data. Publish the approved title and release notes, attach the three per-ABI APKs and checksums, and mark the release Latest. Confirm the repository home page and the public downloads after publication.

The signed release passed a Beta 7 → Alpha 0.1 in-place upgrade on an Android 15 x86_64 emulator. Phone MCP verified two legacy chats in one timeline, the original photo and pin, the draft with quote, the existing role memory, and the text and image model selections. The migrated key authenticated a text reply and a background image-generation request. See [verification](DEV_SUMMARY.md#verification) for coverage.
