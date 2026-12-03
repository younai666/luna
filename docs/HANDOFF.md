# Luna handoff

## Current release

Beta 7 is `1.0.1-beta.7+4010` and uses the original signing certificate for `com.luna.luna.beta`. Earlier official Beta builds can upgrade through **Settings → Check for updates** or by installing the matching APK over the current app. The [release page](https://github.com/younai666/luna/releases/tag/v1.0.1-beta.7) provides three ABI-specific APKs and `SHA256SUMS.txt`.

Start with the [developer summary](DEV_SUMMARY.md) for subsystem entry points, storage and rendering contracts, and [verification](DEV_SUMMARY.md#verification). Use synthetic conversations in a separate emulator profile. Review [data and privacy](PRIVACY.md) before sharing diagnostics.

## Toolchain and checks

| Tool | Version |
| --- | --- |
| Flutter / Dart | `3.47.9` (`c197ca5199e9ee5661e865596c9c07294dfab51c`) / `3.13.7` |
| Rust / FFI generator | `1.99.0` / `flutter_rust_bridge_codegen 2.13.0` |
| Android | JDK 17, SDK 36, Build Tools `36.0.0`, Platform Tools, NDK `28.2.13676358`, minimum API 24 |

Run from the repository root. Use an MSVC Developer PowerShell for Windows Rust host tests. After changing a bridged API, run `flutter_rust_bridge_codegen generate` and review both generated bindings.

```sh
flutter pub get --enforce-lockfile
flutter analyze --no-pub
flutter test --no-pub
cargo test --locked --manifest-path rust/Cargo.toml
```

For an isolated x86_64 emulator build, set `LUNA_LOCAL_TEST_SIGNING=true` and `LUNA_ISOLATED_TEST=true`, then build for `android-x64` and install the APK with `adb install -r`. It uses `com.luna.luna.validation`. For an upgrade check, start with an official signed Beta APK in a test emulator and use the in-app updater or install the new APK in place.

See the [developer summary](DEV_SUMMARY.md#verification) for opt-in public search and real-model checks.

## GitHub release channel

Keep the package ID and signing fingerprint in `android/github-release.properties`. Increase both the semantic version and Android version code for an in-app update. All three ABIs share the version code. Build from the exact release tag on `main`.

For a local signed build, set `LUNA_PUBLIC_BETA=true` and `LUNA_COMPACT_APK=true`. Supply the original keystore by absolute path via `LUNA_KEYSTORE_FILE`, `LUNA_KEYSTORE_PASSWORD`, `LUNA_KEY_ALIAS`, and `LUNA_KEY_PASSWORD`, or via ignored `android/key.properties`. With Python 3.11+ and `ANDROID_HOME` configured, replace the example tag as needed.

```sh
python tool/prepare_github_release.py v1.0.1-beta.7 --check-version
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
flutter build apk --release --no-pub --split-per-abi --target-platform android-arm,android-arm64,android-x64
python tool/prepare_github_release.py v1.0.1-beta.7
```

Stage the three verified APKs and `SHA256SUMS.txt` from `build/github-release/` on a draft. Check the uploaded asset digests. For the homepage **Latest** slot, publish the draft as a public release, clear GitHub's pre-release flag, and set **Latest**. Confirm the tag points to the build commit, `/releases/latest` resolves to the new tag, and the repository homepage shows it in **Releases**. The existing [Actions workflow](../.github/workflows/release.yml) publishes hyphenated versions as GitHub pre-releases when using the four signing secrets.
