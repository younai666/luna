# Luna handoff

## Development checkpoint

December 4, 2026. The development branch includes search routing, provider resilience, incremental memory, per-bubble quotes, default conversational pacing, and long screenshots. See the [developer summary](DEV_SUMMARY.md) for the owning files and [verification](DEV_SUMMARY.md#verification) for the remaining checks.

The published baseline for this checkpoint is [Beta 7](https://github.com/younai666/luna/releases/tag/v1.0.1-beta.7) (`1.0.1-beta.7+4010`, commit `8715b7d`). This session produced an isolated Android debug APK for testing. The existing Beta channel uses `com.luna.luna.beta` and its original signing certificate for in-place upgrades.

## Build and test

- Flutter `3.47.9` / Dart `3.13.7`, Rust `1.99.0`, `flutter_rust_bridge_codegen 2.13.0`.
- Android JDK 17, SDK and Build Tools 36, NDK `28.2.13676358`, minimum API 24.

Run from the repository root. On Windows, run Cargo from an x64 MSVC Developer shell. After changing a bridged API, run `flutter_rust_bridge_codegen generate` and review both Rust and Dart bindings.

```sh
flutter pub get --enforce-lockfile
flutter analyze --no-pub
flutter test --no-pub
cargo test --locked --manifest-path rust/Cargo.toml
```

Use synthetic conversations and a loopback model fixture on an isolated emulator. For the standard isolated build, set `LUNA_LOCAL_TEST_SIGNING=true` and `LUNA_ISOLATED_TEST=true`, build with `flutter build apk --release --no-pub --target-platform android-x64`, and install with `adb install -r`. The isolated release ID is `com.luna.luna.validation`. On the Windows host used in this session, Cargokit hit a directory permission error. Direct NDK compilation and packaging in an isolated build copy provided the tested debug build. See the [privacy guide](PRIVACY.md) before sharing diagnostics.

## GitHub release channel

Keep the package ID and signing fingerprint in `android/github-release.properties`. Bump the app version and the Android version code together. Build all three ABIs from the same tag on `main` with the same version code.

Use the [release workflow](../.github/workflows/release.yml) or build locally with Python 3.11+, `ANDROID_HOME`, `LUNA_PUBLIC_BETA=true`, and `LUNA_COMPACT_APK=true`. Use the original keystore from ignored `android/key.properties` or the `LUNA_KEYSTORE_FILE`, `LUNA_KEYSTORE_PASSWORD`, `LUNA_KEY_ALIAS`, and `LUNA_KEY_PASSWORD` environment variables. Replace the example tag with the intended release tag.

```sh
python tool/prepare_github_release.py v1.0.1-beta.7 --check-version
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
flutter build apk --release --no-pub --split-per-abi --target-platform android-arm,android-arm64,android-x64
python tool/prepare_github_release.py v1.0.1-beta.7
```

Verify the three APKs and `SHA256SUMS.txt` before publication, then test an in-place upgrade from the previous signed Beta in an isolated emulator. The workflow sets the pre-release flag on hyphenated tags. To feature a release in GitHub's **Latest** slot, clear that flag, set **Latest**, and confirm the homepage and `/releases/latest` show the intended tag.
