# Luna handoff

## Local development checkpoint

The December 1, 2026 checkout includes the revised chat delivery, free search, local memory activation, appearance controls, and versioned startup agreement. See [Conversation timeline](DEV_SUMMARY.md#conversation-timeline) for how the model and recall path use the recorded bubble times. Use `lib/widgets/luna_chat_feed.dart` as the reference for the 20-minute and local-day separator boundaries. Keep the generated Rust and Dart bindings in sync when editing `ChatTurnInput`.

The public Beta 4 builds are documented below. See [local verification](DEV_SUMMARY.md#verification) for the development checkpoint checks.

The Pixel 9 real-provider check on December 1 covered timing boundaries, merged sends, request-prefix stability, time-aware recall, and a timeline-marker echo that reached the app from the provider. Two HTTP 200 responses needed a manual retry. See [Pixel 9 real-provider acceptance](DEV_SUMMARY.md#pixel-9-real-provider-acceptance) for measured results and the remaining wording issue. Keep synthetic timestamp fixtures and provider credentials in the isolated emulator profile when reproducing these cases.

The follow-up clarified which time information describes a chat gap and added terminal validation to OpenAI-compatible JSON replies. The activity-duration probes passed on the emulator. The original HTTP 200 failures did not recur in the replay. See [message gaps and reply validation](DEV_SUMMARY.md#follow-up-on-message-gaps-and-reply-validation).

## Current release

**Beta 4** is `1.0.1-beta.4+4005`, built from `fb8f51d` and published under `v1.0.1-beta.4`. The original Beta 4 release entry now serves the new APKs for `arm64-v8a`, `armeabi-v7a`, and `x86_64`, plus `SHA256SUMS.txt`. Existing `1.0.0-beta.4+4004` installations can update from **Settings → Check for updates** or the automatic launch check. See the [release](https://github.com/younai666/luna/releases/tag/v1.0.1-beta.4) and [verification](DEV_SUMMARY.md#verification).

This refresh replaces the default immersive prompt. Older factory defaults migrate by exact match. Edited prompts, blank prompts, and typing speed are preserved.

## Where to work

- Flutter/Dart owns UI and conversation state. Start with `lib/main.dart`, `lib/widgets/luna_chat_feed.dart`, and `lib/widgets/liquid_glass_input_bar.dart` for chat changes.
- Rust owns provider requests, context, search, memory, and updates. Use the [developer summary](DEV_SUMMARY.md) for the subsystem entry points and data contracts.
- Kotlin bridges Android services. GLSL implements Liquid Glass and the soft chat edges. Keep UI copy to action labels, useful states, and actionable errors. Compare matched screenshots on a compiled release build for shader changes. Public screenshots use English synthetic chats from the signed Android build. See the [project gallery](../README.md).

## Toolchain and checks

| Tool | Version |
| --- | --- |
| Flutter / Dart | `3.47.9` (`c197ca5199e9ee5661e865596c9c07294dfab51c`) / `3.13.7` |
| Rust / FFI generator | `1.99.0` / `flutter_rust_bridge_codegen 2.13.0` |
| Android | JDK 17, SDK 36, Build Tools `36.0.0`, Platform Tools, NDK `28.2.13676358`, minimum API 24 |

Run from the repository root. On Windows, use an MSVC Developer PowerShell for Rust host tests. After a bridged API changes, run `flutter_rust_bridge_codegen generate` and review both generated bindings.

```sh
flutter pub get --enforce-lockfile
flutter analyze --no-pub
flutter test --no-pub
cargo test --locked --manifest-path rust/Cargo.toml
```

The 50-turn memory regression uses a mock provider. For the opt-in live evaluation, supply `LUNA_MEMORY_EVAL_BASE_URL`, `LUNA_MEMORY_EVAL_MODEL`, and `LUNA_MEMORY_EVAL_API_KEY`, then run `cargo test --locked --manifest-path rust/Cargo.toml live_memory_api_evaluation -- --ignored --nocapture`.

To install a separate emulator test build, set `LUNA_LOCAL_TEST_SIGNING=true` and `LUNA_ISOLATED_TEST=true`, then build for `android-x64` and install `app-x86_64-release.apk` with `adb install -r`. This uses `com.luna.luna.validation` and its own data. For an actual Beta upgrade test, start with the previous official APK and use the in-app updater.

## GitHub release channel

Keep `com.luna.luna.beta` and the original Beta signing certificate pinned in `android/github-release.properties`. Increase both `versionName` and `versionCode` for an in-app update. The client discovers a newer semantic version by its GitHub tag and expects the APK names to match that tag. Use the same version code for every ABI.

| Local environment | Ignored `android/key.properties` | GitHub Actions secret |
| --- | --- | --- |
| `LUNA_KEYSTORE_FILE` | `storeFile` | `LUNA_KEYSTORE_BASE64` |
| `LUNA_KEYSTORE_PASSWORD` | `storePassword` | `LUNA_KEYSTORE_PASSWORD` |
| `LUNA_KEY_ALIAS` | `keyAlias` | `LUNA_KEY_ALIAS` |
| `LUNA_KEY_PASSWORD` | `keyPassword` | `LUNA_KEY_PASSWORD` |

For a local public build, check out the exact tag, supply the original keystore by absolute path, and set `LUNA_PUBLIC_BETA=true` and `LUNA_COMPACT_APK=true`. With Python 3.11+ and `ANDROID_HOME` configured, run:

```sh
python tool/prepare_github_release.py v1.0.1-beta.4 --check-version
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
flutter build apk --release --no-pub --split-per-abi --target-platform android-arm,android-arm64,android-x64
python tool/prepare_github_release.py v1.0.1-beta.4
```

Use the intended tag in both verifier commands. Publish all three verified APKs and `SHA256SUMS.txt` from `build/github-release/`. For a new release through CI, run **Publish GitHub APKs** from `main` with the existing tag and the four signing secrets. Confirm the public assets and test the update from the previous official build. Android asks for install confirmation and requests this source's install permission when needed.
