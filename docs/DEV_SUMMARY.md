# Developer guide

Luna targets Android. Flutter renders the interface and manages conversation state. Rust handles model and search requests, provider configuration, context compaction, and per-character memory. Kotlin provides the Android photo picker, image handling, and Android Keystore integration.

| Area | Implementation |
| --- | --- |
| Chat and session state | `lib/main.dart`, `lib/models/luna_chat_models.dart` |
| Conversation history and media | `lib/services/luna_chat_storage.dart` |
| Provider settings and secure storage | `lib/screens/customize_screen.dart`, `lib/screens/image_model_screen.dart`, `lib/services/luna_secure_vault.dart` |
| Provider requests, image generation, and search | `rust/src/api/provider_config.rs`, `rust/src/api/chat_completion.rs`, `rust/src/api/image_generation.rs`, `rust/src/api/web_search.rs` |
| Context and character memory | `rust/src/api/context_compaction.rs`, `rust/src/api/character_memory.rs` |
| Native Android integration | `android/app/src/main/kotlin/com/luna/luna/MainActivity.kt` |
| Generated Rust bindings | `lib/src/rust/`, `rust/src/frb_generated.rs` |
| Appearance and Liquid Glass | `lib/theme/`, `lib/widgets/`, `shaders/` |
| Launcher artwork | `assets/icon/` holds the source artwork; Android packages the density-specific resources in `android/app/src/main/res/` |

## Completed optimization pass

- Chat storage uses a background isolate for JSON I/O, serializes and coalesces writes, and does not retain a pre-deletion recovery snapshot. The schema remains unchanged; the stored snapshot is still whole-history.
- Feed updates avoid rescanning unchanged message lists, use existing text-layout geometry for selection, and decode static images to their display crop. Original animated GIF playback is preserved. HTTP clients reuse connection pools, and large media is processed in chunks; Base64 still crosses the bridge.
- Release builds have locked dependencies, an optional compact APK layout, explicit signing, an isolated test ID, and portable Rust source paths in binaries. The default keeps mmap-friendly native libraries. The arm64 compact APK measures 9.65 MB unsigned versus 20.36 MB for the baseline; this is not installed size.

## Composer-only soft edge refinement

The default, shader-enabled feed now leaves an extra 16 dp of crisp text above the composer where view size permits: the soft-edge threshold is 36 dp above the bar instead of 52 dp. The lighter quintic approach blends back into the original ramp by 16 dp inside the bar, restoring the 15-sample kernel and original attenuation in the deeper glass. The first prototype used nine samples throughout the bottom; the high-radius kernel made vertical streaks behind the bar more visible, so the reduced kernel is now restricted to the light transition above the bar, where the radius is at most seven texture pixels. The original bottom fade endpoint and pure-black cutoff remain. The top threshold, 15-sample kernel, attenuation, and status-pill implementation remain unchanged.

The two `ImageFiltered` passes still cover the viewport. The 15-to-9 reduction applies only to texture lookups per eligible light-blur pixel per pass, not to whole-frame GPU time. Wallpaper mode and the non-shader fallback are unchanged.

Targeted verification: Dart analysis of the feed and signed ARM64/x86_64 Release builds passed. The first prototype was compared on the emulator with the keyboard closed and with the photo menu open; that comparison exposed the streaks. The revised build launched, but the synthetic fixture did not return the matching long reply, so the revised overlapping-bubble appearance is not visually verified. No matched expanded-keyboard result or GPU timing was collected.

## Verification

The [build guide](HANDOFF.md) lists the dependency, lint, test, and build commands used by contributors and CI. Flutter widget tests cover conversation round-trip persistence and deletion, selection controls, and visual interactions. Rust tests cover model configuration, parsing, search routing, and memory isolation. The opt-in Rust live test contacts a configured provider and requires your own credentials and synthetic data.

For a device smoke test, verify launch and chat, the Android photo picker, image and GIF playback, restart recovery, and conversation cleanup on a compatible emulator or device. Testing live providers can incur charges.

Before attaching diagnostics to an issue, replace credentials, private endpoints, device identifiers, absolute paths, prompts, responses, and media with synthetic examples. See the [privacy notes](PRIVACY.md) for the data handled by each feature.
