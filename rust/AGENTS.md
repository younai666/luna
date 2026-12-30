# Rust Guidelines (`rust/`)

- **Minimal check:** `cargo test --locked --manifest-path rust/Cargo.toml --lib -- <module>::`
- **Strict checks:** `cargo clippy --locked --manifest-path rust/Cargo.toml --all-targets -- -D warnings`, `cargo deny --manifest-path rust/Cargo.toml check`, `cargo shear --manifest-path rust/Cargo.toml`
- **Hard rules:**
  - Keep `panic = "unwind"` in `[profile.release]` (`flutter_rust_bridge` needs `catch_unwind`).
  - Keep `#[cfg_attr(frb_expand, flutter_rust_bridge::frb(ignore))]` on every new internal submodule under `rust/src/api/**`.
  - Never modify `src/frb_generated.rs` by hand; run `flutter_rust_bridge_codegen generate` and verify with `..\tool\check.ps1 -Bridge`.
  - Never reintroduce `chrono`, `aws-lc-rs`, `aws-lc-sys`, `android_logger`, or `regex`; use `jiff` and `reqwest` with `rustls-no-provider` + `ring` + `webpki-roots` via the shared HTTP client builder.
  - Use `#[unsafe(no_mangle)]` (Edition 2024), explicit `unsafe { ... }` blocks with `// SAFETY:` comments, and avoid `.unwrap()` in production code.
  - Keep `progress_handler` and `EXPLAIN QUERY PLAN` working when editing `LIBSQLITE3_FLAGS` in `.cargo/config.toml`.
  - Android release linker flags live in `rust_builder/cargokit/build_tool/lib/src/builder.dart::_configureAndroidRelease()`, not `.cargo/config.toml` (`CARGO_ENCODED_RUSTFLAGS` overrides it).
  - Never log secrets or keys; wrap sensitive byte buffers in `Zeroizing`.
