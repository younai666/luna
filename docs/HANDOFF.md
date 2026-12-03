# Luna handoff

## Development checkpoint

December 4, 2026. `main` carries the WeChat-style 3-tab refactor (`Luna` / `朋友圈` / `我`), single continuous chat per character (sidebar and multi-session UI removed with lossless legacy merge), circular character avatars (`avatar_path`), floating crystal Liquid Glass dock, single-pass Impeller metaball `+` / `...` droplet menus, deferred confirm-to-create role flow, role-scoped models and Keys, light warm-ivory default appearance, and unified spring motion. See the [developer summary](DEV_SUMMARY.md) for architecture contracts and [verification](DEV_SUMMARY.md#verification) for test and emulator results.

The published baseline for this checkpoint is [Beta 7](https://github.com/younai666/luna/releases/tag/v1.0.1-beta.7) (`1.0.1-beta.7+4010`, commit `8715b7d`). The Beta channel uses `com.luna.luna.beta` and its original signing certificate for in-place upgrades.

## Build and test

- Flutter `3.47.9` / Dart `3.13.7`, Rust `1.99.0`, `flutter_rust_bridge_codegen 2.13.0`.
- Android JDK 17, SDK and Build Tools 36, NDK `28.2.13676358`, minimum API 24.

Run from `luna-app/`. On Windows, run Cargo with x64 MSVC headers/libs in environment. After changing a bridged Rust API, run `flutter_rust_bridge_codegen generate` and review both Rust and Dart bindings.

```sh
flutter pub get --enforce-lockfile
flutter analyze --no-pub
flutter test --no-pub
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

Use the [release workflow](../.github/workflows/release.yml) or build locally with Python 3.11+, `ANDROID_HOME`, `LUNA_PUBLIC_BETA=true`, and `LUNA_COMPACT_APK=true` using the original keystore (`android/key.properties` or `LUNA_KEYSTORE_*` env vars):

```sh
python tool/prepare_github_release.py v1.0.1-beta.7 --check-version
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
flutter build apk --release --no-pub --split-per-abi --target-platform android-arm,android-arm64,android-x64
python tool/prepare_github_release.py v1.0.1-beta.7
```

Verify the three APKs and `SHA256SUMS.txt` before publishing, then test an in-place upgrade from the previous signed Beta on an isolated emulator.
