# Flutter / Dart Guidelines (`lib/`)

- **Minimal check:** `flutter analyze --no-pub` and `flutter test --no-pub test/<suite>_test.dart`
- **UI redlines (U1–U4):**
  - Import `prism_ui` **only** via `import 'package:luna/theme/luna_prism.dart' as prism;`.
  - Never use raw `Icon(...)`, `Icons.*`, or `CupertinoIcons.*`; use `LunaGlyph`.
  - Default `standard` mode must remain 100% shader-free (skip `liquid_glass.frag` and `soft_scroll_edge.frag`).
  - Never wrap `prism.PressSurface` in `LunaElasticPress`/`InkWell`, and never pass an async closure to `setState(() => asyncExpr)`.
  - Route stateful FRB calls (`character_memory`, `provider_config`, `chat_completion`, `group_chat`, `private_chat`, `stickers`) through `LunaRustBridge` / `LunaGroupBridge`.
  - Keep `GlobalMaterialLocalizations.delegates` + `LunaPrismLocalizationsDelegate`, OLED achromatic neutrals (`R == G == B`), and semantic test `Key`s intact.
  - Never edit `lib/src/rust/` or `lib/widgets/luna_icons.dart` manually.
- **Types & state:** Respect `strict-casts`, `strict-inference`, and `strict-raw-types`; avoid new `dynamic` outside required Flutter SDK route/delegate APIs.
