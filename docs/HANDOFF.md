# Build and release

Run the commands from the repository root. Use a checkout of the exact release commit to rebuild it.

## Rendering, search, and verification handoff

- The chat feed uses `shaders/soft_scroll_edge.frag` through two nested `ImageFiltered` passes; the composer is implemented in `lib/widgets/liquid_glass_input_bar.dart`. The composer refinement only changes the bottom transition. Keep the top soft edge and status pill as the visual reference; leave the deep glass on the original kernel unless a matched visual comparison shows no streaking regression. See the [developer summary](DEV_SUMMARY.md#composer-only-soft-edge-refinement) for the ramp and sampling choices.
- `shaders/liquid_glass.frag` now renders unified crystal-clear Liquid Glass across pills, multi-line composers, and tall settings/persona cards (no `cardBodyFactor` opacity jump). `lib/screens/immersive_mode_screen.dart` and `lib/screens/persona_screen.dart` standardize card parameters to `rimIntensity: 0.60` and `frostStrength: 0.38`.
- Silent zero-key web search (`rust/src/api/web_search.rs`, `rust/src/api/chat_completion.rs`) uses proactive pre-grounding for high-confidence real-time queries and explicit search/cross-check prompts, strips command/interrogative filler while anchoring undated freshness queries to the current year, trips `HardWall` failover on DuckDuckGo Lite HTTP `202`, enforces multi-engine quorum (`>= 4` hits across `>= 2` SERP engines), and annotates source hostnames for cross-checking without exposing URLs to the user.
- Silent directive extraction and image delivery (`rust/src/api/chat_completion.rs`, `rust/src/api/image_generation.rs`, `lib/services/luna_directive_sanitizer.dart`, `lib/main.dart`) tolerate single/asymmetric/full-width brackets and minor JSON drift (missing/trailing commas, truncated objects), scrub any unclosed directives or echoed `[用户发送了一张图片]` placeholders on both Rust and Dart sides, purify assistant history across live turns/compaction/memory, and split text after `GEN_IMAGE`/`GEN_GIF` into `ChatReplyResultDto.post_image_segments` delivered naturally after the photo lands (suppressed if image generation fails).
- The latest local verification baseline is clean: `flutter analyze --no-pub` (0 issues), 26 Flutter tests passed, 33 locked Rust unit tests passed, and 1 opt-in live test skipped. Android 15 x86_64 was verified on an isolated Release APK (`com.luna.luna.validation`) across multi-turn live retake/resend photo runs with zero directive or placeholder leaks. For later localized work, follow the [targeted validation policy](../CONTRIBUTING.md); do not rerun unrelated suites. Phone MCP and any helper Python used for local verification live outside this repository and are not bundled in Luna. See [performance verification](PERFORMANCE.md) for the baseline and emulator variance.
- For shader refinements, verify a compiled Release shader and the affected surfaces with matched screenshots. Keep findings for closed composer, expanded keyboard, and animation separate; do not infer GPU frame time from the number of shader lookups.
- Deliver installable APK files directly, one per ABI, not a ZIP. For emulator checks alongside an existing installation, use the isolated ID described below. For public release, use the project's own signing key; never use a debug-signed APK to replace an unrelated installation.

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

### Public Beta channel

For GitHub pre-releases, set `LUNA_PUBLIC_BETA=true` and provide the complete release signing configuration above. This builds the public Beta (`com.luna.luna.beta`) with the launcher label **Luna** under a distinct app ID, so existing non-Beta installations and their data are unaffected while Beta 1 users can upgrade in place. Do not enable local test signing. Use the same Beta signing key (`luna-beta.p12`) for subsequent Beta updates and back it up privately; do not commit it. Increment the build number for each update. Use `LUNA_COMPACT_APK=true` if distributing the compact per-ABI APKs. Keep the Git tag aligned with the APK version name, publish each APK directly, and include SHA-256 checksums.

The specified tool versions and lockfiles support rebuilding from a clean checkout. Android Release Rust builds remap checkout and Cargo registry source paths to portable prefixes. A bit-for-bit reproduction also depends on the host environment and signing inputs. The checksum identifies each published artifact.
