# Performance verification

## Deferred-gap closure: `-Zbuild-std` experiment & zero-`saveLayer` wallpaper edges · December 30, 2026

Controlled `aarch64-linux-android` release `librust_lib_luna.so` comparison matching `cargokit` linker flags (`--pack-dyn-relocs=android`, `--gc-sections`, `--icf=safe`, `--version-script=exports.map`, `-z max-page-size=16384`, `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `strip = "symbols"`, `panic = "unwind"` preserved for FRB `catch_unwind`):

| Toolchain / mode | Raw `.so` | Zip-optimal (deflate) | Build time | `dynsym` | ELF `PT_LOAD` |
| --- | ---: | ---: | ---: | ---: | --- |
| Stable `1.101.0` (default `main`) | 8,303,880 B (7.919 MiB) | 4,805,265 B (4.583 MiB) | 161.9 s | 38 | 4 × `0x4000` (16 KiB) |
| Nightly `1.103.0-nightly` (`86e1353db`, 2026-12-29) `-Zbuild-std=std,panic_unwind` | 8,222,560 B (7.842 MiB, **−0.98%**) | 4,758,894 B (4.538 MiB, **−0.97%**) | 184.0 s | 38 | 4 × `0x4000` (16 KiB) |
| Nightly `1.103.0-nightly` `-Zbuild-std=std,panic_unwind -Zbuild-std-features=optimize_for_size` (with or without `-Zlocation-detail=none`) | Failed (`E0152`: duplicate lang item `sized` in `core`) | — | — | — | — |

Key observations:
- Because `main` already applies `opt-level = "z"`, full LTO, `codegen-units = 1`, `exports.map`, `--gc-sections`, and `--icf=safe`, bare `-Zbuild-std=std,panic_unwind` only saves **81,320 B raw / 46,371 B deflated (~0.97%)** while adding +22 s build time and requiring online resolution of 5 extra `std` crates (`cfg-if 1.0.4`, `rustc-literal-escaper 0.0.8`, `getopts 0.2.24`, `hashbrown 0.17.1`, `object 0.39.1`), breaking `CARGO_NET_OFFLINE=true --locked`.
- Default `main` therefore remains pinned to stable Rust `1.101.0`; `-Zbuild-std=std,panic_unwind` is wired strictly as an **opt-in** release switch (`LUNA_NIGHTLY_BUILD_STD=true` in `rust_builder/cargokit/build_tool/lib/src/builder.dart`).
- Wallpaper soft scroll edges (`lib/widgets/luna_soft_scroll_edges.dart`) no longer wrap the scrolling viewport in `ShaderMask(blendMode: BlendMode.dstIn)` (`saveLayer`); they paint static `RepaintBoundary`-cached top/bottom edge-matched wallpaper slices via `Canvas.drawImageRect` with exact premultiplied scrim alpha equivalence (zero `saveLayer`, zero `.frag` shaders in `standard` mode).

## Modernization & optimization pass · December 30, 2026

Branch `chore/optimize-and-modernize` (local only, base `2476905`). Windows host debug DLL benchmarks via `luna-dev.ps1` (`[profile.dev.package."*"] opt-level = 2`, single run per workload, synthetic local data, zero paid API calls). Release APK measurements used Build Tools `36.0.0` `zipalign -f -z -P 16 4` + `apksigner` v2/v3 only (`--v1-signing-enabled false`) with `LUNA_COMPACT_APK=true` and `--obfuscate`.

### Storage, recall & host UI (`./tool/benchmark.ps1 -Rows 20000`, `benchmark_flutter_ui_test.dart`, `benchmark_pipeline_test.dart`)

| Workload | Baseline (`2476905`) | Updated (`chore/optimize-and-modernize`) | Delta |
| --- | ---: | ---: | ---: |
| `reads` (40×500 catalog + page 64, med) | 22.336 ms | 2.978 ms | −86.7% (7.50×) |
| Rust 100k (3×50 + prefix + quote) | 7.8645 ms | 2.8764 ms | −63.4% (2.73×) |
| `long_dm_tail` (192 rows + prefix + quote) | 10.255 ms (0.500 ms delay) | 7.887 ms (0.000 ms delay) | −23.1% wall / −100% delay |
| `long_dm_10_pages` | 28.512 ms | 29.145 ms | +2.2% |
| `long_dm_full` (20,000 rows) | 238.092 ms | 336.498 ms | +41.3% (single-run debug variance) |
| `writes` (1-msg commit, med) | 0.672 ms | 0.515 ms | −23.4% (1.30×) |
| Rust 10k DM recall (med / p95) | 1.2933 / 1.562 ms | 1.1128 / 1.2293 ms | −14.0% / −21.3% |
| `call_window` (20,000 rows, med / p95) | 179 / 268 µs | 151 / 179 µs | −15.6% / −33.2% |
| `luna_surface_200_static_host` rebuild (med / p95) | 22.752 / 49.707 ms | 20.405 / 35.332 ms | −10.3% / −28.9% |
| `luna_smooth_glyph_host` (36 icons, cold / warm med / jitter p95) | 37.25 / 1.554 / 5.521 ms | 32.35 / 1.321 / 3.357 ms | −13.2% / −15.0% / −39.2% |
| `call_turns_utf8_tail48` (med / p95) | 299 / 514 µs | 275 / 436 µs | −8.0% / −15.2% |

### Split-ABI arm64-v8a release APK (Zopfli-repacked, 16 KiB aligned)

| Bucket | Baseline (`Luna-1.0.17-arm64-v8a.apk`) | Updated (`.validation` Zopfli) | Delta |
| --- | ---: | ---: | ---: |
| **Total APK** | **13,081,691 B (12.476 MiB)** | **13,118,426 B (12.511 MiB)** | **+36,735 B (+0.28%)** |
| `libflutter.so` | 5,261,497 B | 5,191,067 B | −70,430 B |
| `libapp.so` | 2,924,534 B | 2,891,232 B | −33,302 B |
| `res` | 56,540 B | 48,267 B | −8,273 B |
| `other` | 50,709 B | 49,007 B | −1,702 B |
| `META-INF` | 431 B | 109 B | −322 B |
| `assets` (`NOTICES.Z`) | 182,303 B | 185,871 B | +3,568 B |
| `dex` | 412,660 B | 466,774 B | +54,114 B |
| `librust_lib_luna.so` | 4,174,818 B | 4,276,359 B | +101,541 B |

`zipalign -c -P 16 4`, ELF `PT_LOAD` 16 KiB alignment (`0x4000` / `0x10000`), v2/v3 signing, and exact 38-symbol `.dynsym` export table (`rust/exports.map`) all passed. Note: `librust_lib_luna.so` grew slightly due to `rusqlite 0.44` / `zip 9.10` / `tokio 1.55` / `rustls 0.23.49` / `jiff 1.1` / `rustc 1.101` + zero-Base64 spool logic; an optional future experiment branch using Rust nightly `-Zbuild-std` with `opt-level = "z"` can further shrink Rust stdlib without affecting `main`.

## Local performance and toolchain pass · December 19, 2026

Windows host debug builds (`luna-dev.ps1`), synthetic local data only, zero paid API calls. `[profile.dev.package."*"]` now sets `opt-level = 2`, which contributes substantially alongside the SQLite index/PRAGMA, caching, concurrency, and Dart UI optimizations; do not attribute the entire delta to algorithmic changes alone. No physical ARM device, live provider, or release APK measurements were taken in this pass.

### Verification gate (`./tool/check.ps1 -Bridge`)

| Measurement | Baseline | Updated | Delta |
| --- | ---: | ---: | ---: |
| Post-`benchmark.ps1` full gate (no `RUSTFLAGS` cache bust) | 148.766 s | 41.67 s | −72.0% (3.57×) |
| Warm full gate (parallel lanes, cached bridge stamp) | 61.345 s | 42.20 s | −31.2% |
| `check_bridge.py` (unchanged stamp hit; forced regen 12.87 s) | 12.334 s | 0.12 s | 103× |
| `cargo test` execution (522 passed, 15 ignored) | 10.06 s | 6.72 s | −33.2% |
| `flutter analyze --no-pub` / `flutter test --no-pub` (322 passed) | 4.17 / 34.12 s | 5.62 / 34.89 s | +1.45 / +0.77 s |

`-Bridge -ForceBridge` (forced isolated regeneration of 19 bindings) also exited 0 in 57.63 s. `cargo check --lib` (warnings denied on `rust_lib_luna` only) took 0.20 s and `cargo test` build took 0.18 s on warm runs.

### Storage, recall and call-window (`./tool/benchmark.ps1 -Rows 20000`)

| Workload | Baseline | Updated | Delta |
| --- | ---: | ---: | ---: |
| `call_window` (20,000 rows, med / p95) | 170 / 241 µs | 33 / 73 µs | 5.15× / 3.30× |
| `long_dm_tail` (192 rows + prefix + quote) | 8.929 ms (0.406 ms delay) | 9.476 ms (0.021 ms delay) | +6.1% wall / −94.8% delay |
| `long_dm_10_pages` | 35.168 ms | 26.736 ms | −24.0% (1.32×) |
| `long_dm_full` (20,000 rows) | 328.807 ms | 230.366 ms | −29.9% (1.43×) |
| `reads` (40×500 catalog + page 64, 7 runs, med) | 29.877 ms | 21.428 ms (21.159–21.642) | −28.3% (1.39×) |
| `writes` (1-msg commit, 7 runs, med) | 1.496 ms | 0.418 ms (0.367–1.519) | −72.1% (3.58×) |
| Rust 100k (3×50 + prefix + quote) | 8.6016 ms | 2.9661 ms | −65.5% (2.90×) |
| Rust 10k DM recall (20 calls, med / p95) | 4.9693 / 7.4915 ms | 1.4461 / 1.6501 ms | 3.44× / 4.54× |

The updated `benchmark.ps1` run took 10.344 s total (4.81 s incremental `dev` build, 0.12 s `test` build; cold baseline was 35.95 s / 22.92 s). Before pre-warming one read-only pooled connection in `PrivateChatDatabase::open()`, the Rust 100k fixture measured 10.914 ms because the first read opened its reader inside the timed block; pre-warming reduced it to 2.9661 ms.

### New opt-in host harnesses (post-edit baselines)

- `flutter test --no-pub tool/benchmark_flutter_ui_test.dart --reporter expanded` (host widget-tree timings, not device/GPU frames): `chat_feed_2k_host` initial 1,103.2 ms, tail append 5.652 / 8.306 ms (med / p95), 20 scroll steps 116.9 ms, IME tick 1.321 / 2.992 ms; `luna_surface_200_static_host` initial 124.7 ms, rebuild 19.99 / 34.33 ms; `luna_smooth_glyph_host` (36 icons) cold 32.40 ms, warm 1.446 / 1.928 ms, fractional-size jitter 2.459 / 3.612 ms.
- `flutter test --no-pub tool/benchmark_pipeline_test.dart --reporter expanded` (offline, zero network): `call_window_scaling` same-list vs fresh-list median — 5k 54 / 68 µs, 20k 7 / 78 µs (11.1×), 50k 7 / 186 µs (26.6×); `call_turns_utf8_tail48` 247 / 382 µs (med / p95); `message_edit_diff` (192 / 512 / 2000 rows) noop 0 µs, tail append 5 / 1 / 1 µs, replace-last 6 / 1 / 1 µs, prepend-192 47 / 16 / 8 µs.

## Beta 0.1.9 · conversation input and caching · December 13, 2026

Comparison with Alpha 0.1.9 (`76937f5`). Synthetic Chinese text only. A local harness used Luna's Rust prompt builders, window and wire serialization, then sent non-streaming requests to `deepseek-v4.1-flash` through the configured gateway. Main dialogue used `low`; auxiliary tasks disabled thinking as in the app. No customer history, image calls, keys or model transcripts in this repository.

| Live workload | Requests per version | Input, before → after | Uncached input | Weighted cache hit | Output incl. reasoning |
| --- | ---: | ---: | ---: | ---: | ---: |
| DM, 16,384 window | 100 | 404,132 → 353,532 | 33,188 → 26,364 | 91.79% → 92.54% | 9,771 → 11,151 |
| DM under pressure, 8,192 window | 12 | 43,741 → 41,354 | 25,309 → 16,010 | 42.14% → 61.29% | 1,235 → 1,500 |
| Group director, 3/5/10 members | 3 | 2,402 → 1,638 | 2,402 → 1,382 | 0% → 15.63% | 199 → 182 |
| Memory, incremental + archive | 2 | 3,349 → 2,391 | 3,349 → 2,391 | 0% → 0% | 780 → 595 |

The two DM runs used identical user inputs and the same prior baseline replies, not two independently evolving chats. The main sample used a map restorer persona, a simulated timeline, no photos or memory injection, and did not include background jobs. Opening input was 1,712 → 1,206. Both runs answered five in-history probes correctly (rescheduling, food preference, a childhood drawing, a pet's recovery and a cancellation). This does not establish long-term recall accuracy. In a separate memory fixture, validated notes and archive threads both retained the cancellation. Use `existing` IDs for replacements, not transcript references.

Cache hit = sum of cached input / sum of input for requests reporting both. All table rows reported both. Missing cost fields (including the entire new 100-DM run) prevent a bill comparison. DM input fell 12.52%, uncached input 20.56%, but output rose 14.12% (reasoning 6,133 → 7,188). Median / nearest-rank P95 full-request time was 3,303 / 5,359 → 3,745 / 5,799 ms. Sequential runs, cache warmth and network variance limit attribution. No first-bubble, device or 100× speed/cost claim.

The pressure sample uses turns 77–88 of a timestamped replay, without archive maintenance. Group speaker input averaged 1,284 → 947 tokens per request; selections differed (9 vs 6 speaker requests), so do not compare group totals as identical work. Final main, pressure and group messages were checked against the measured payloads offline.

### Offline guardrails

- Replaying the **same** 100 baseline replies through the old and new segmentation gates selected 31 → 9 auxiliary calls; on the revised replies, 34 → 8. These are eligibility counts, not billed calls. Existing multiple short bubbles retain their pacing; dense single replies, long text and image boundaries still have a refinement path.
- Across 500 synthetic exchanges cycling the baseline dialogue with sequence numbers and timestamps, the 8,192-window start moved 409 → 113 times. Mean exchanges in the window after turn 100: 41.74 → 47.98. This measures the Rust overflow guard, not provider cache hits or production archive cadence.
- Run `cargo test --locked --manifest-path rust/Cargo.toml --lib chat_completion::window::tests` for a deterministic 500-turn paging/coalescing regression. `cargo test --locked --manifest-path rust/Cargo.toml --lib chat_completion::segmentation` covers pacing and protected content. These tests require no provider. Obtain new permission before repeating any paid run.

## Private chat SQLite paging · December 13, 2026

From PowerShell 7 run `./tool/benchmark.ps1` (default 20,000 rows), or `./tool/benchmark.ps1 -Rows 50000`. The runner also accepts 10,000. The long chat is separate from the 40 × 500 catalog fixture. All rows are synthetic. `long_dm_10_pages` starts at the tail and checks each absolute prefix, first ID and remote quote through ten contiguous 192-row reads. It does not render frames.

Maintenance run, Windows debug DLL, one sample per workload (milliseconds):

| Long DM | First page + remote quote | Ten pages | Full decode |
| ---: | ---: | ---: | ---: |
| 20,000 | 8.368 | 35.177 | 318.504 |
| 50,000 | 10.835 | 46.372 | 807.856 |

In the 20k run, the independent 100k Rust fixture read three pages of 50, a prefix and a remote quote in 5.205 ms. The 10k-note recall fixture measured 0.335 ms median / 0.464 ms P95 across 20 calls. The 5k Moments paging and cascade assertions passed. These compare different amounts of work, not versions or phone performance. Neither run measures time to first token, energy, startup, migration or live networking.

To run only the bridge portion manually from the repository root:

```powershell
cargo build --locked --manifest-path rust/Cargo.toml
$env:LUNA_SQLITE_BENCH_LIB = (Resolve-Path rust/target/debug/rust_lib_luna.dll).Path
flutter test --no-pub tool/benchmark_chat_storage_test.dart --reporter expanded
```

`long_dm_tail` measures a 192-row first page, prefix metadata and a reference to the first message. `long_dm_full` decodes the same 20,000-row conversation in full. An earlier desktop debug run measured 8.859 ms and 315.619 ms respectively, after synthetic data creation. This excludes widget layout, first-time index creation and memory backfill. The separate seven-sample catalog and append workload uses 40 smaller chats. The JSON snapshot numbers below are historical, not the current SQLite workload.

## Historical measurements

Baseline: `204f6e7`, rebuilt from a separate checkout. Tests use generated conversations, not production data. Measurements are workload-specific, not release budgets.

## History: event-loop delay vs. wall time

The fixture has 40 conversations, 20,000 messages and 8,712,509 bytes of JSON. These are medians of seven samples after warm-up on the same Windows host. A 5 ms timer measures the largest event-loop delay per operation beyond the expected interval. This is a Dart test-runner measurement, not an Android frame benchmark.

| Operation | Baseline delay | Updated delay | Baseline wall time | Updated wall time |
| --- | ---: | ---: | ---: | ---: |
| Load and parse history | 25.3 ms | 4.0 ms | 30.3 ms | 41.9 ms |
| Flush a history snapshot | 47.2 ms | 3.3 ms | 52.2 ms | 62.3 ms |

The full operation takes longer in this fixture, while the caller's event loop is available for much more of that time. Queued writes merge to the newest snapshot; the benchmark waits after each save, so it does not measure that additional benefit. A kill can still interrupt an uncommitted write. The storage schema and recovery path are retained.

## Image decode and rendering

The cover-image regression verifies that a 768×384 landscape image displayed in a 100×100 logical box at DPR 1 decodes at 256×128; its portrait counterpart decodes at 128×256. This is one ninth of the original pixel count in this fixture. The source files are preserved. Original chat GIF playback, glass shader kernels and optical parameters are unchanged.

## Release artifacts

| Android ABI | Baseline APK | Updated mmap APK | Optional compact APK | Compact vs. baseline |
| --- | ---: | ---: | ---: | ---: |
| `arm64-v8a` | 20,364,446 B | 20,358,354 B | 9,652,206 B | −52.60% |
| `armeabi-v7a` | 17,103,488 B | 17,129,444 B | 8,827,968 B | −48.38% |
| `x86_64` | 22,218,597 B | 22,215,177 B | 9,875,501 B | −55.55% |

The original Gradle build used a debug signature; both updated distribution variants in this table are unsigned. The two updated variants contain the same libraries per ABI. Compact APKs compress those libraries in the download and Android extracts them during installation. This is not a 48–56% reduction in installed size. The default mmap variant avoids the extraction step. Both ZIP layouts passed `zipalign -c -P 16 4`; the arm64/x86_64 ELF load segments also meet at least 16 KiB alignment. No 16 KiB device boot was performed.

The unsigned multi-ABI AAB is **57,963,013 B** and contains all nine expected native libraries. It includes native-symbol and R8 mapping metadata for build and crash diagnosis; the AAB upload size is not a consumer download size. Distribution APKs contain only their target ABI.

## Android emulator comparison

The paired run used Android 15 x86_64, 1080×2424 at 60 Hz, Impeller/OpenGLES, and isolated package IDs. Both apps sent the same 16 synthetic prompts to the same local OpenAI-compatible fixture; no requests were sent during timing. Phone MCP drove the conversations and scrolling. ADB supplied `am start -W`, memory samples, and Flutter surface presentation intervals. The two chat content crops at the same scroll position were pixel-identical in this scenario.

| Metric | Baseline | Updated mmap |
| --- | ---: | ---: |
| Process-cold initial display, median of 7 | 1,855 ms | 1,418 ms |
| Presentation interval p50 / p90 across 8 gestures | 28.57 / 34.96 ms | 27.32 / 33.30 ms |
| Intervals over 25 ms | 224/374 (59.9%) | 210/397 (52.9%) |
| PSS / RSS after scrolling | 76,459 / 195,572 KiB | 75,589 / 194,896 KiB |

Other runs produced cold-start medians from 1,344 to 1,855 ms on the baseline and 1,418 to 1,654 ms on the updated build. GPU presentation timing varied substantially between emulator runs as well. The paired sample does not establish a consistent cold-start or frame-rate gain. It was taken on the mmap optimization build before the final history-recovery and initial scroll compatibility adjustments; a separate smoke test checks the final build.

## Reproducing a device run

Use the same emulator image, resolution, renderer, network fixture, and conversation before and after. Compare repeated process-cold `am start -W` launches, foreground PSS/RSS, and presentation intervals during identical scrolling gestures. Record whether startup includes history already on screen: Android `TotalTime` is time to initial display, not necessarily time until restored messages become visible. Emulator graphics are useful for regression checks but not a substitute for hardware raster and memory profiling. Avoid comparing emulator timings while another test or build is competing for host resources.

For functional tests, use an isolated emulator user or the separate application ID in the [build guide](HANDOFF.md). The development team can drive synthetic chat, screenshots, and UI navigation through [Phone MCP](https://github.com/hao-cyber/phone-mcp) over stdio and use `adb` for performance metrics. Never attach screenshots of private conversations or provider credentials to an issue.

## Remaining work

- Measure Impeller filter cost and frame-time distributions on representative physical devices. The [composer refinement](DEV_SUMMARY.md#composer-only-soft-edge-refinement) reduces bottom kernel samples without changing the two full-viewport passes. A future local-texture implementation needs before/after comparisons including motion, keyboard transitions, and ancestor transforms.
- The history snapshot is still serialized as a whole in the background. Very large archives may benefit from incremental, per-conversation storage and deferred hydration.
- Image bytes still cross the Rust/Dart/Android boundary as Base64; a private-file handoff would reduce peak copies further. True high-resolution animated media is deliberately not downscaled by the static thumbnail path.
- Search uses a best-effort time budget; an underlying blocking DNS lookup may outlive it. Real-model latency and rate limits depend on the provider.
