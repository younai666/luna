# Luna Agent Guide

Luna is an Android AI character chat app (Flutter UI, Rust storage/recall/model protocols, Kotlin Android services).

## Exact Commands (from `luna-app/` after `. ..\playground\scripts\luna-dev.ps1`)

- **Locate domain/symbols first:** `python tool/locate.py <keyword>` (`--json`, `--refs <symbol>`, `--domain <1-14>`)
- **Fast safety/links check:** `python -B tool/check_sources.py --report-hotspots`
- **Full gate (parallel):** `.\tool\check.ps1 -Bridge` (`-Json`, `-Clippy`, `-Deny`, `-Shear` optional)
- **Structural rules:** `sg scan --rule rules/<name>.yml` (5 error rules; `rust-no-prod-unwrap.yml` is advisory)
- **Rust extra checks:** `cargo shear rust` (directory arg, not `--manifest-path`), `cargo deny --manifest-path rust/Cargo.toml check bans licenses sources`
- **Benchmarks:** `.\tool\benchmark.ps1 -Rows 20000`
- **Debug APK (single ABI):** `flutter build apk --debug --target-platform android-arm64 --no-pub`

## Boundaries

- **Always:** Check Git status and read owning code/tests before editing; keep private & group data isolated; use synthetic fixtures; run the smallest covering test (plus `-Bridge` on FRB changes); leave concise handoff updates when behavior or open gaps shift.
- **Ask First:** DB schema migrations (`memory.sqlite3` v27 / `private_chat.sqlite3` v1), FRB signature/DTO changes, new runtime dependencies, pushing/tagging/publishing releases, deleting historical archives.
- **Never:** Change `panic = "unwind"` in `rust/Cargo.toml` (FRB relies on `catch_unwind`), hand-edit generated bindings (`rust/src/frb_generated.rs`, `lib/src/rust/`), commit secrets/private data, call paid LLM APIs, record audio, or touch `Pixel_9_Android_15`.

## Layout & Skip Zone

- `lib/` — Flutter UI, chat engine, state bridges (see [lib/AGENTS.md](lib/AGENTS.md))
- `rust/src/` — SQLite v27, recall, protocols, JNI (see [rust/AGENTS.md](rust/AGENTS.md))
- `android/` — Kotlin services, media/EXIF, R8, Gradle (see [android/AGENTS.md](android/AGENTS.md))
- `tool/` — gates, bridge check, locator, benchmarks, release verifier
- **Skip by default:** `rust/src/frb_generated.rs`, `lib/src/rust/`, `lib/widgets/luna_icons.dart`, `docs/DEV_SUMMARY.md` (history only).

## Deep References (Load On Demand)

- Current contracts, redlines & gaps: [docs/HANDOFF.md](docs/HANDOFF.md)
- 14-domain routing & FRB boundaries: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- Contribution & perf baselines: [CONTRIBUTING.md](CONTRIBUTING.md), [docs/PERFORMANCE.md](docs/PERFORMANCE.md)
