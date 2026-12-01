# Luna handoff

## Local development checkpoint

The current December 1, 2026 local development checkpoint on `main` builds above `dfd1379` (`fefb46c`, tagged `v1.0.1-beta.5`) with a full-stack security, reliability, zero-cost optimization, and HTTP stack deduplication pass:

- **HTTP & dependency unification**: Removed `ureq` cleanly from `rust/Cargo.toml`; unified DoH lookup, provider probing/catalogs, streaming chat, image generation (150s per-request timeout), and GitHub updater requests onto reused `reqwest::Client` pools with shared helpers in `provider_config.rs` and merged 4-hop entry/redirect validation in `app_update.rs`.
- **Rust & storage safety**: Added RAII `ActiveGuard` cleanup in `request_tasks::run`, capped `OpenAiStream::output` (`MAX_OUTPUT_BYTES`) with first-line-only BOM stripping, added Unix `0o600` + dir `sync_all` in `atomic_file.rs`, eliminated the `.bak` rename primary-missing window in `luna_chat_storage.dart`, and enforced case-insensitive domain suffix checks alongside narrowed IPv6 Fake-IP pools in `provider_endpoint.rs`.
- **SQLite, parsing, & shader performance**: Switched `memory/store.rs` to a persistent connection pool with WAL pragmas (`synchronous = NORMAL`, `temp_store = MEMORY`, `cache_size = -8000`), `prepare_cached`, and lock-free `Store::current()` initialization; replaced `serde_json::Value` in `openai_stream.rs` with zero-alloc borrowed structs; replaced ReDoS-prone directive regexes in `luna_directive_sanitizer.dart` with an O(N) balanced-JSON scanner and fast code-unit pre-check; precomputed uniform-derived constants and light vectors on Dart CPU for `liquid_glass.frag` (with `CLAMP_TO_EDGE`, `exp2`, `LiquidGlassGeometry` value equality, and `ImageFilter` reuse); and precomputed `_FeedLayoutMeta` + async wallpaper checks + non-`saveLayer` solid edge scrims in `luna_chat_feed.dart`.
- **Android bridge**: Marshalled `postSuccess` / `postError` onto `runOnUiThread`, applied shared `resolveAllowedMediaFile` whitelist checks to `encodePhotoForVision`, and added upfront `slot` whitelist validation (`text` / `image`) in `MainActivity.kt`.

This checkpoint passed `flutter analyze --no-pub`, all **133** Flutter tests, and **147** Rust tests (`--locked`, five opt-in network tests skipped), plus an isolated Android `x86_64` Release build (`com.luna.luna.validation`, `25.0 MB`) verified end-to-end on the Pixel 9 emulator (live text/image provider probes, 5-turn streaming chat with zero leaked directives, SQLite memory write/re-read persistence, `SurfaceFlinger` scroll pacing at 60 Hz / `17.34 ms` avg frame delta, and in-app update check). Keep synthetic fixtures and provider credentials only in the isolated emulator profile. See [verification](DEV_SUMMARY.md#verification).

## Published Beta 5 reference

**Beta 5** is `1.0.1-beta.5+4006`, built from `fefb46c` and published as the repository Latest Release under `v1.0.1-beta.5` with signed APKs for `arm64-v8a`, `armeabi-v7a`, and `x86_64`, plus `SHA256SUMS.txt`. Existing Beta 4 (`1.0.1-beta.4+4005` or `1.0.0-beta.4+4004`) installations can update in place from **Settings → Check for updates** or by installing the matching signed APK over the existing app. Starting from Beta 5, in-app update discovery automatically falls back to `github.com/.../releases/latest` + `SHA256SUMS.txt` when shared proxy IPs hit GitHub API rate limits. See the [release](https://github.com/younai666/luna/releases/tag/v1.0.1-beta.5) and [verification](DEV_SUMMARY.md#verification).

## Where to work

- Flutter/Dart owns UI and conversation state. Start with `lib/main.dart`, `lib/widgets/luna_chat_feed.dart`, and `lib/widgets/liquid_glass_input_bar.dart` for chat changes. The chat feed defines the 20-minute and local-day separator behavior.
- Rust owns provider requests, context, search, memory, and updates. Use the [developer summary](DEV_SUMMARY.md) for the subsystem entry points and data contracts.
- Kotlin bridges Android services. GLSL implements Liquid Glass and the soft chat edges. Keep UI copy to action labels, useful states, and actionable errors. Compare matched screenshots on a compiled release build for shader changes. Public screenshots use English synthetic chats from the signed Android build. See the [project gallery](../README.md).

## Toolchain and checks

| Tool | Version |
| --- | --- |
| Flutter / Dart | `3.47.9` (`c197ca5199e9ee5661e865596c9c07294dfab51c`) / `3.13.7` |
| Rust / FFI generator | `1.99.0` / `flutter_rust_bridge_codegen 2.13.0` |
| Android | JDK 17, SDK 36, Build Tools `36.0.0`, Platform Tools, NDK `28.2.13676358`, minimum API 24 |

Run from the repository root. On Windows, use an MSVC Developer PowerShell for Rust host tests. After changing a bridged API such as `ChatTurnInput`, run `flutter_rust_bridge_codegen generate` and review the Rust and Dart bindings.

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
python tool/prepare_github_release.py v1.0.1-beta.5 --check-version
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
flutter build apk --release --no-pub --split-per-abi --target-platform android-arm,android-arm64,android-x64
python tool/prepare_github_release.py v1.0.1-beta.5
```

Use the intended tag in both verifier commands. Publish all three verified APKs and `SHA256SUMS.txt` from `build/github-release/`. For a new release through CI, run **Publish GitHub APKs** from `main` with the existing tag and the four signing secrets. Confirm the public assets and test the update from the previous official build. Android asks for install confirmation and requests this source's install permission when needed.
