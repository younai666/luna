# Rust Guidelines (`rust/`)

- **Minimal check:** `cargo test --locked --manifest-path rust/Cargo.toml --lib -- <module>::`
- **Strict checks:** `cargo clippy --locked --manifest-path rust/Cargo.toml --lib -- -D warnings`, `cargo deny --manifest-path rust/Cargo.toml check bans licenses sources`, `cargo shear rust`
- **Hard rules:**
  - Keep `panic = "unwind"` in `[profile.release]` (`flutter_rust_bridge` needs `catch_unwind`).
  - Keep `#[cfg_attr(frb_expand, flutter_rust_bridge::frb(ignore))]` on every new internal submodule under `rust/src/api/**`.
  - Never modify `src/frb_generated.rs` by hand; run `flutter_rust_bridge_codegen generate` and verify with `..\tool\check.ps1 -Bridge`.
  - Never reintroduce `chrono`, `aws-lc-rs`, `aws-lc-sys`, `android_logger`, or `regex`; use `jiff` and `reqwest` (`0.12.28` + `rustls-tls-webpki-roots` + `ring`; `0.13` forces `rustls-platform-verifier`) via the shared HTTP client builder.
  - Use `#[unsafe(no_mangle)]` (Edition 2024), explicit `unsafe { ... }` blocks with `// SAFETY:` comments, and avoid `.unwrap()` in production code.
  - Keep `progress_handler` and `EXPLAIN QUERY PLAN` working when editing `LIBSQLITE3_FLAGS` in `.cargo/config.toml`; never slice `include_str!("*.sql")` on `--` comments (slice on DDL tokens like `CREATE TABLE ...`).
  - Android release linker flags live in `rust_builder/cargokit/build_tool/lib/src/builder.dart::_configureAndroidRelease()`, not `.cargo/config.toml` (`CARGO_ENCODED_RUSTFLAGS` overrides it). Keep `rust/exports.map` aligned to actually defined symbols (`ld.lld` runs `--no-undefined-version`, currently 38 exported symbols).
  - Image IPC spools (`luna_vision_spool`, `luna_gen_spool`) must canonicalize and verify `starts_with` the private app root before reading, moving, or deleting.
  - Never log secrets or keys; wrap sensitive byte buffers in `Zeroizing`.
