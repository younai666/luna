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

## Unified Liquid Glass material & web search grounding (1.0.0 Beta 2)

- **Unified Liquid Glass across pills and tall cards**: `shaders/liquid_glass.frag` removes the height-dependent `cardBodyFactor` fill branch so tall settings/persona cards and multi-line composers retain the same translucent OLED crystal finish and optical rim sheen as single-line floating pills. `lib/screens/immersive_mode_screen.dart` and `lib/screens/persona_screen.dart` align all `LiquidGlassCard` instances to `rimIntensity: 0.60` and `frostStrength: 0.38`.
- **Resilient multi-engine web search (`rust/src/api/web_search.rs`)**: Expanded total/per-request search budgets (`9s` / `5s`), added HTTP status detection so DuckDuckGo Lite `202` anti-bot challenges trip `HardWall` circuit-breaker failover immediately, hardened `parse_yahoojp_html` (`<h3>` priority with `sw-Card Algo` / `sw-CardBase` fallback), and enforced a multi-engine quorum (`>= 4` hits across `>= 2` independent SERP engines unless direct Open-Meteo weather hits). Fixed `extract_weather_city` to use word-boundary stopword filtering so city names containing `"in"` (such as `Beijing` or `Berlin`) are preserved intact. `format_silent_search_context` now includes a `2,800`-character budget, source host labels for official-vs-secondary cross-checking, and strict grounding rules against extrapolating unmentioned versions or fixes.
- **First-turn real-time grounding & follow-up rescue (`rust/src/api/chat_completion.rs`)**: Added proactive silent pre-grounding for explicit search/verification commands (including Chinese/English cross-check phrases and bare follow-ups resolved from the prior user turn) and high-confidence live-fact queries (latest versions, patch fixes, weather, quotes, breaking news), preventing non-thinking fast models from answering with stale cutoff versions on the first turn. Fallback query cleaning strips command wrappers, stray punctuation, and verbose interrogative filler while anchoring undated freshness queries to the current calendar year. Unsearched replies that cite stale prior years on real-time queries also trigger automatic rescue grounding.
- **Public Beta packaging**: `LUNA_PUBLIC_BETA=true` keeps the `com.luna.luna.beta` application ID and Beta signing identity for seamless upgrades from Beta 1 while displaying the launcher name as **Luna**.

## Verification

The [build guide](HANDOFF.md) lists the dependency, lint, test, and build commands used by contributors and CI. Flutter widget tests cover conversation round-trip persistence and deletion, selection controls, and visual interactions. Rust tests cover model configuration, parsing, search routing, query cleaning, proactive/fallback grounding, and memory isolation. The opt-in Rust live test contacts a configured provider and requires your own credentials and synthetic data.

For 1.0.0 Beta 2, targeted verification ran `flutter analyze --no-pub`, locked Rust unit tests (`cargo test --locked`), visual inspection of the chat feed, multi-line composer, settings, persona, and immersive-mode screens on an Android 15 x86_64 emulator, and multi-turn live search/cross-check runs (including DuckDuckGo `202` HardWall failover, Open-Meteo city weather, recent software releases, and 2026 factual queries). Free search snippets remain subject to upstream indexing lag on very recent releases.

For a device smoke test, verify launch and chat, the Android photo picker, image and GIF playback, restart recovery, and conversation cleanup on a compatible emulator or device. Testing live providers can incur charges.

Before attaching diagnostics to an issue, replace credentials, private endpoints, device identifiers, absolute paths, prompts, responses, and media with synthetic examples. See the [privacy notes](PRIVACY.md) for the data handled by each feature.
