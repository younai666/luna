# Android / Kotlin Guidelines (`android/`)

- **Minimal check:** `.\android\gradlew.bat -p android :app:compileDebugKotlin` (and `tool/LunaRestoreTest.kt` when editing `LunaRestore.kt`)
- **Hard rules:**
  - Keep main thread free of bitmap/avatar decoding and disk I/O (offload before `deliveryHandler.post`).
  - Bound all wake locks and blocking `future.get` calls; call overlay denial must never end a voice call.
  - Keep SQLite `detached_jobs` as the single active-job source of truth (no shadowing Kotlin running maps).
  - Keep `LunaNativeBridge`, `ProviderVpnObserver`, Room/WorkManager, and Startup keep rules intact in `app/proguard-rules.pro`.
  - Preserve 16 KiB ELF/ZIP alignment (`zipalign -f -z -P 16 4` on compact releases) and `android/github-release.properties`.
  - Isolated testing uses `LUNA_LOCAL_TEST_SIGNING=true`, `LUNA_ISOLATED_TEST=true` (`com.luna.luna.validation`), and `Luna_UX_Audit_Android_15`. Never touch `Pixel_9_Android_15`.
  - Android Rust linker flags (`--gc-sections`, `--icf=safe`, `exports.map`) are injected in `rust_builder/cargokit/build_tool/lib/src/builder.dart::_configureAndroidRelease()`.
