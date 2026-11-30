# Build and release

Run the commands from the repository root. Use a checkout of the exact release commit to rebuild it.

## Beta 4 handoff

- The Beta 4 Android refresh uses `1.0.1-beta.4+4005`. The higher release tag lets builds on `1.0.0-beta.4+4004` discover it in the in-app updater. Keep `com.luna.luna.beta` and the pinned release certificate. The three signed APKs and `SHA256SUMS.txt` ship together.
- Chat state now persists per-conversation composer drafts with quote IDs and retained images. The send queue keeps failure status on the original user bubble and rolls back incomplete assistant delivery before retry. Grouping and time separators are view-layer decisions.
- Explicit questions about past conversations can retrieve adjacent original user messages from the same conversation, with a 120 ms wait budget on the Rust lookup. Live public search uses its own routing and deduplication. The Android VPN observer informs the Rust resolver when system Fake-IP routing applies.
- Current release screenshots and their provenance live in the [project gallery](../README.md). Demo chats use English and synthetic data. Capture from the signed Android build and keep credentials and personal content out of public screenshots.

## Project handoff

- Flutter/Dart owns the interface and conversation state. Rust owns model requests, provider configuration, search, release metadata and downloads, and conversation memory. Kotlin bridges Android services, and GLSL provides the Liquid Glass and soft-edge effects.
- Chat entry points are `lib/main.dart`, `lib/widgets/luna_chat_feed.dart`, and `lib/widgets/liquid_glass_input_bar.dart`. Rust keeps directive parsing, response streaming, quotes, recall, and typing rhythm under `rust/src/api/chat_completion/`.
- Settings include multiple saved provider keys, Check for updates, Global logs with export, and About Luna with the repository and author. The in-app updater checks after the first frame and selects newer compatible GitHub APKs. See the [GitHub release channel](#github-release-channel) for package and signing requirements.
- Keep interface copy to action labels, useful state, and actionable errors. For changes to Liquid Glass or the soft chat edge, compare matched screenshots from a compiled Release shader. See the [composer refinement](DEV_SUMMARY.md#composer-only-soft-edge-refinement) for the existing sampling trade-offs.
- The November 30, 2026 verification passed Flutter analysis, 75 Flutter tests, and 66 locked Rust tests. The opt-in live memory evaluation was skipped. ARM64 and x86_64 Release APKs built and passed signature verification. The isolated x86_64 emulator passed an in-place upgrade and targeted chat and provider checks. See the [developer summary](DEV_SUMMARY.md#verification) for coverage and the [performance comparison](DEV_SUMMARY.md#audit-performance-comparison) for measured results.

## Conversation memory

Rust owns `luna_core/memory.sqlite3`. The chat snapshot is the source for visible history, quotes, and attachments. SQLite indexes conversation text and checkpoints against both the conversation and its role. First load migrates valid legacy observations, preserves pins, and filters obvious noise and duplicates. Legacy files are kept until the role's memory is cleared or the role is deleted. Relative dates use the device-local date captured with the source message when available.

The Observer normally keeps eight recent user turns and commits six-turn blocks. A low configured token threshold can trigger an earlier six-turn block. One background response supplies the rolling summary and observations for a transactional checkpoint. The Reflector consolidates observations and synthesizes a core impression. The memory page lets the user switch roles, pin and edit notes, refresh the impression, and clear a role's memory.

The default 50-turn regression uses a mock model and a temporary database. To enable the live evaluation, set `LUNA_MEMORY_EVAL_BASE_URL`, `LUNA_MEMORY_EVAL_MODEL`, and `LUNA_MEMORY_EVAL_API_KEY`, then run `cargo test --locked --manifest-path rust/Cargo.toml live_memory_api_evaluation -- --ignored --nocapture`.

## Toolchain

- Flutter **3.47.9** stable, revision `c197ca5199e9ee5661e865596c9c07294dfab51c`, with Dart **3.13.7**.
- Rust **1.99.0** via `rustup`. Select the Rust Android targets for the APKs you intend to build.
- JDK **17**, Android SDK Platform **36**, Build Tools **36.0.0**, Platform Tools, and NDK **28.2.13676358**. The app's minimum API level is **24**.
- The repository includes the Gradle wrapper. `flutter` generates the local SDK paths for the Android project.

Install the Android packages using Android Studio's SDK Manager or the Android SDK command-line tools. Make `flutter`, `rustup`, `cargo`, `java`, `adb`, and `sdkmanager` available from the shell. If the SDK licenses have not been accepted, run `flutter doctor --android-licenses` and review them. For Rust host tests on Windows with the MSVC toolchain, install Visual Studio Build Tools with C++ and a Windows SDK, then use a Developer PowerShell where `link.exe` is available.

```sh
sdkmanager "platform-tools" "platforms;android-36" "build-tools;36.0.0" "ndk;28.2.13676358"
rustup target add aarch64-linux-android x86_64-linux-android
flutter doctor -v
flutter pub get --enforce-lockfile
flutter analyze --no-pub
flutter test --no-pub
cargo test --locked --manifest-path rust/Cargo.toml
```

Map Flutter targets to Android ABIs and Rust targets as follows.

| Flutter target | Android ABI | Rust target |
| --- | --- | --- |
| `android-arm64` | `arm64-v8a` | `aarch64-linux-android` |
| `android-arm` | `armeabi-v7a` | `armv7-linux-androideabi` |
| `android-x64` | `x86_64` | `x86_64-linux-android` |

Generated Dart and Rust bindings are tracked. After changing a bridged Rust API, run `cargo install flutter_rust_bridge_codegen --version 2.13.0 --locked` once, then run `flutter_rust_bridge_codegen generate` and review the generated diff. Ordinary builds use the committed bindings.

## Build and verify an APK

```sh
flutter build apk --release --target-platform android-arm64 --split-per-abi --no-pub
```

The output is `build/app/outputs/flutter-apk/app-arm64-v8a-release.apk`. Run the same command with `android-x64` for an x86_64 emulator. Use `android-arm` only for a device that needs 32-bit ARM and first install its Rust target. Every APK should contain `libflutter.so`, `libapp.so`, and `librust_lib_luna.so` under its target `lib/<abi>/` directory. Inspect the ZIP entries before sharing it. The GitHub Actions verification build produces an unsigned arm64 APK and a SHA-256 checksum.

For an emulator smoke test, build an installable APK by temporarily setting `LUNA_LOCAL_TEST_SIGNING=true` for the build command. This uses the local debug key for testing. In PowerShell, set the variable with `$env:LUNA_LOCAL_TEST_SIGNING = 'true'` before the command and remove it with `Remove-Item Env:LUNA_LOCAL_TEST_SIGNING` afterward. The default release build is unsigned.

```sh
adb devices
adb -s <device-serial> install -r build/app/outputs/flutter-apk/app-x86_64-release.apk
```

Use the matching APK for the actual device architecture. A package signed by a different key cannot update an existing installation. Uninstalling clears Luna's local app data. To install beside an existing Luna on the same emulator, build with both `LUNA_LOCAL_TEST_SIGNING=true` and `LUNA_ISOLATED_TEST=true`. This uses the separate `com.luna.luna.validation` application ID and does not share the production app's data. Do not publish this build.

For a smaller direct-download APK, set `LUNA_COMPACT_APK=true` when building. Android then extracts compressed native libraries at installation. The default APK keeps native libraries page-aligned for in-place loading. Check archive size, installed size, and device startup on the same release build before choosing packaging for distribution.

## Sign a release

Supply the complete set of signing settings through the environment or the ignored `android/key.properties` file. The environment takes precedence when configured.

| Environment variable | `android/key.properties` field |
| --- | --- |
| `LUNA_KEYSTORE_FILE` | `storeFile` |
| `LUNA_KEYSTORE_PASSWORD` | `storePassword` |
| `LUNA_KEY_ALIAS` | `keyAlias` |
| `LUNA_KEY_PASSWORD` | `keyPassword` |

Use an absolute keystore path to avoid path resolution differences. Keep the keystore and credentials in private storage. Keep the same signing identity for upgrades. Verify the signed APK using `apksigner verify --verbose --print-certs` from Android Build Tools and compare the certificate fingerprint with your release key. Publish the signed per-ABI APKs and SHA-256 checksums for direct installation. For Play distribution, use `flutter build appbundle --release --no-pub` with the upload key and use the store's ABI delivery. Existing `build/` output can contain artifacts from an earlier build or a different ABI. Package and hash only the current verified files.

### GitHub release channel

Keep `com.luna.luna.beta` and the original Beta keystore (`luna-beta.p12`) for every GitHub APK. The expected certificate SHA-256 is pinned in `android/github-release.properties` and checked during signing and artifact verification. Beta 1 and Beta 2 used Flutter's ABI offsets, with a highest published code of `4002`. Beta 3 used code `4003`. The Beta 4 refresh declares `1.0.1-beta.4+4005` in `pubspec.yaml`. Use one code across all APK ABIs and increase it with each release. Create the matching version tag on `main` before packaging.

For a local release build, check out the release tag, set `LUNA_PUBLIC_BETA=true`, and supply the four signing values above. Set `LUNA_COMPACT_APK=true` to match the GitHub build. With Python 3.11+ and `ANDROID_HOME` configured, run:

```sh
python tool/prepare_github_release.py v1.0.1-beta.4 --check-version
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
flutter pub get --enforce-lockfile
flutter build apk --release --no-pub --split-per-abi --target-platform android-arm,android-arm64,android-x64
python tool/prepare_github_release.py v1.0.1-beta.4
```

The verifier checks that the version and code advance from previous tags and that all three APKs match the release package, version, signature, and target ABI. Publish the staged APKs and `SHA256SUMS.txt` together from `build/github-release/`.

For GitHub Actions, configure these repository Secrets and run **Publish GitHub APKs** from `main` with the existing release tag.

| Secret | Value |
| --- | --- |
| `LUNA_KEYSTORE_BASE64` | Base64 of the original Beta keystore file |
| `LUNA_KEYSTORE_PASSWORD` | Keystore password |
| `LUNA_KEY_ALIAS` | Alias of the Beta signing key |
| `LUNA_KEY_PASSWORD` | Password of the signing key |

The workflow decodes the keystore on the runner and uses the built-in GitHub token to publish the verified files. Beta 1 and Beta 2 predate the in-app updater. Users of those builds can install a signed GitHub APK over the existing app using Android's installer. Later builds can initiate the same installation from the update dialog. Android supplies the install confirmation and the per-app permission prompt when required.

The specified tool versions and lockfiles support rebuilding from a clean checkout. Android Release Rust builds remap checkout and Cargo registry source paths to portable prefixes. A bit-for-bit reproduction also depends on the host environment and signing inputs. The checksum identifies each published artifact.
