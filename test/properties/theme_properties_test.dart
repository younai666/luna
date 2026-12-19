import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_prism_localizations.dart';
import 'package:luna/theme/luna_theme.dart';

import 'property_harness.dart';

double _wcagContrast(Color a, Color b) {
  final la = a.computeLuminance() + 0.05;
  final lb = b.computeLuminance() + 0.05;
  return la > lb ? la / lb : lb / la;
}

bool _isAchromatic(Color c) {
  final r = (c.r * 255.0).round();
  final g = (c.g * 255.0).round();
  final b = (c.b * 255.0).round();
  return r == g && g == b;
}

AppearanceConfigDto _genAppearance(PropertyRandom rng, int _) {
  const surfaceStyles = <String>['standard', 'liquid_glass', 'unknown', ''];
  const themeModes = <String>['system', 'light', 'dark', 'auto', ''];
  const colorStyles = <String>['vivid', 'tinted', 'soft', 'monochrome', 'bad'];
  final presets = <String>['custom_colors', 'sakura', 'ocean', 'midnight', ''];
  return AppearanceConfigDto(
    presetId: rng.pick(presets),
    accentColor: Gen.anyArgb(rng),
    chatBgColor: Gen.anyArgb(rng),
    chatBgImagePath: '',
    settingsBgColor: Gen.anyArgb(rng),
    settingsBgImagePath: '',
    userBubbleColor: Gen.anyArgb(rng),
    aiBubbleColor: Gen.anyArgb(rng),
    surfaceStyle: rng.pick(surfaceStyles),
    themeMode: rng.pick(themeModes),
    pureBlack: rng.nextBool(),
    colorStyle: rng.pick(colorStyles),
    monetEnabled: rng.nextBool(),
    homeWallpaperSeed: Gen.optionalSeed(rng),
    chatWallpaperSeed: Gen.optionalSeed(rng),
    customColorMask: rng.nextInt(1 << 5),
  );
}

void main() {
  group('Theme & Appearance property tests', () {
    test('INV-D01: AppearanceConfigDto.copyWith preserves unspecified fields', () {
      checkProperty<(AppearanceConfigDto, bool)>(
        'copyWith preserves presetId and all untouched fields',
        trials: 200,
        generate: (rng, size) => (_genAppearance(rng, size), rng.nextBool()),
        format: (v) =>
            'presetId=${v.$1.presetId}, pureBlack=${v.$1.pureBlack} -> ${v.$2}',
        property: (input) {
          final (cfg, nextPureBlack) = input;
          final updated = cfg.copyWith(pureBlack: nextPureBlack);
          expect(updated.pureBlack, nextPureBlack);
          expect(updated.accentColor, cfg.accentColor);
          expect(updated.chatBgColor, cfg.chatBgColor);
          expect(updated.settingsBgColor, cfg.settingsBgColor);
          expect(updated.userBubbleColor, cfg.userBubbleColor);
          expect(updated.aiBubbleColor, cfg.aiBubbleColor);
          expect(updated.surfaceStyle, cfg.surfaceStyle);
          expect(updated.themeMode, cfg.themeMode);
          expect(updated.colorStyle, cfg.colorStyle);
          expect(updated.monetEnabled, cfg.monetEnabled);
          expect(updated.homeWallpaperSeed, cfg.homeWallpaperSeed);
          expect(updated.chatWallpaperSeed, cfg.chatWallpaperSeed);
          expect(updated.customColorMask, cfg.customColorMask);
          // Also check presetId preservation!
          expect(
            updated.presetId,
            cfg.presetId,
            reason: 'copyWith dropped non-default presetId',
          );
        },
      );
    });

    test('INV-D02: Appearance enum string keys roundtrip bijectively', () {
      for (final style in LunaSurfaceStyle.values) {
        final key = lunaSurfaceStyleKey(style);
        expect(lunaDefaultAppearance.copyWith(surfaceStyle: key).parsedSurfaceStyle, style);
      }
      for (final mode in ThemeMode.values) {
        final key = lunaThemeModeKey(mode);
        expect(lunaDefaultAppearance.copyWith(themeMode: key).parsedThemeMode, mode);
      }
      for (final style in prism.ColorStyle.values) {
        final key = lunaColorStyleKey(style);
        expect(lunaDefaultAppearance.copyWith(colorStyle: key).parsedColorStyle, style);
        expect(lunaColorStyleLabel(style).trim(), isNotEmpty);
      }
      checkProperty<String>(
        'unknown appearance keys always fall back safely',
        trials: 200,
        generate: (rng, size) => Gen.richString(rng, size),
        shrink: Shrink.string,
        property: (raw) {
          final cfg = lunaDefaultAppearance.copyWith(
            surfaceStyle: raw,
            themeMode: raw,
            colorStyle: raw,
          );
          if (raw != 'liquid_glass') {
            expect(cfg.parsedSurfaceStyle, LunaSurfaceStyle.standard);
          }
          if (raw != 'light' && raw != 'dark') {
            expect(cfg.parsedThemeMode, ThemeMode.system);
          }
          if (raw != 'tinted' && raw != 'soft' && raw != 'monochrome') {
            expect(cfg.parsedColorStyle, prism.ColorStyle.vivid);
          }
        },
      );
    });

    test('INV-D03 & INV-D04: Monet dual-source seed isolation and opacity', () {
      checkProperty<(AppearanceConfigDto, Color?, int)>(
        'home ignores chatWallpaperSeed; chat prefers chat->home->system->fallback; alpha==0xFF',
        trials: 300,
        generate: (rng, size) => (
          _genAppearance(rng, size),
          rng.nextBool(0.6) ? Color(Gen.opaqueArgb(rng)) : null,
          Gen.anyArgb(rng),
        ),
        format: (v) =>
            'monet=${v.$1.monetEnabled} homeSeed=0x${v.$1.homeWallpaperSeed.toRadixString(16)} '
            'chatSeed=0x${v.$1.chatWallpaperSeed.toRadixString(16)} '
            'sys=${v.$2?.toARGB32().toRadixString(16)} mask=${v.$1.customColorMask}',
        property: (input) {
          final (cfg, sysAccent, altChatSeed) = input;

          final home = LunaThemeResolver.resolveSeed(
            cfg,
            systemAccent: sysAccent,
            preferChatWallpaper: false,
          );
          final homeWithDifferentChatSeed = LunaThemeResolver.resolveSeed(
            cfg.copyWith(chatWallpaperSeed: altChatSeed),
            systemAccent: sysAccent,
            preferChatWallpaper: false,
          );
          // Strict isolation: changing chatWallpaperSeed MUST NOT affect home seed/source.
          expect(homeWithDifferentChatSeed.seed, home.seed);
          expect(homeWithDifferentChatSeed.source, home.source);

          final chat = LunaThemeResolver.resolveSeed(
            cfg,
            systemAccent: sysAccent,
            preferChatWallpaper: true,
          );

          final expectedFallback = cfg.isCustomColor(LunaCustomColorBit.accent)
              ? Color(cfg.accentColor | 0xFF000000)
              : LunaColors.sakuraPink;

          if (!cfg.monetEnabled) {
            expect(home.source, LunaMonetSource.fallback);
            expect(home.seed, expectedFallback);
            expect(chat.source, LunaMonetSource.fallback);
            expect(chat.seed, expectedFallback);
          } else {
            if (cfg.homeWallpaperSeed != 0) {
              expect(home.source, LunaMonetSource.wallpaper);
              expect(home.seed, Color(cfg.homeWallpaperSeed | 0xFF000000));
            } else if (sysAccent != null) {
              expect(home.source, LunaMonetSource.system);
              expect(home.seed, sysAccent);
            } else {
              expect(home.source, LunaMonetSource.fallback);
              expect(home.seed, expectedFallback);
            }

            if (cfg.chatWallpaperSeed != 0) {
              expect(chat.source, LunaMonetSource.wallpaper);
              expect(chat.seed, Color(cfg.chatWallpaperSeed | 0xFF000000));
            } else if (cfg.homeWallpaperSeed != 0) {
              expect(chat.source, LunaMonetSource.wallpaper);
              expect(chat.seed, Color(cfg.homeWallpaperSeed | 0xFF000000));
            } else if (sysAccent != null) {
              expect(chat.source, LunaMonetSource.system);
              expect(chat.seed, sysAccent);
            } else {
              expect(chat.source, LunaMonetSource.fallback);
              expect(chat.seed, expectedFallback);
            }
          }

          // Opaque seed alpha invariant.
          expect(home.seed.toARGB32() >>> 24, 0xFF);
          expect(chat.seed.toARGB32() >>> 24, 0xFF);
        },
      );
    });

    test('INV-D05 & INV-D06: Pure-black OLED neutrals are strictly achromatic and dark-only', () {
      checkProperty<(int, prism.ColorStyle, Brightness)>(
        'pureBlack dark scheme has R==G==B across all neutral surfaces and text tokens',
        trials: 200,
        generate: (rng, _) => (
          Gen.opaqueArgb(rng),
          rng.pick(prism.ColorStyle.values),
          rng.pick(Brightness.values),
        ),
        format: (v) =>
            'seed=0x${v.$1.toRadixString(16)} style=${v.$2} brightness=${v.$3}',
        property: (input) {
          final (seedArgb, style, brightness) = input;
          final cfg = lunaDefaultAppearance.copyWith(
            pureBlack: true,
            themeMode: brightness == Brightness.dark ? 'dark' : 'light',
            colorStyle: lunaColorStyleKey(style),
            monetEnabled: true,
            homeWallpaperSeed: seedArgb,
          );
          final resolved = LunaThemeResolver.resolve(
            cfg,
            platformBrightness: brightness,
          );

          if (brightness == Brightness.light) {
            expect(resolved.pureBlack, isFalse);
            return;
          }

          expect(resolved.pureBlack, isTrue);
          final s = resolved.prismScheme;
          expect(s.surface, const Color(0xFF000000));
          expect(s.surfaceDim, const Color(0xFF000000));
          expect(s.surfaceContainerLowest, const Color(0xFF000000));
          final neutrals = <String, Color>{
            'surface': s.surface,
            'surfaceDim': s.surfaceDim,
            'surfaceBright': s.surfaceBright,
            'surfaceContainerLowest': s.surfaceContainerLowest,
            'surfaceContainerLow': s.surfaceContainerLow,
            'surfaceContainer': s.surfaceContainer,
            'surfaceContainerHigh': s.surfaceContainerHigh,
            'surfaceContainerHighest': s.surfaceContainerHighest,
            'outlineVariant': s.outlineVariant,
            'onSurface': s.onSurface,
            'onSurfaceVariant': s.onSurfaceVariant,
          };
          for (final entry in neutrals.entries) {
            expect(
              _isAchromatic(entry.value),
              isTrue,
              reason: '${entry.key}=${entry.value} is not achromatic (R==G==B)',
            );
          }
          // Check contrast of onSurface & onSurfaceVariant on pure black OLED canvas.
          expect(_wcagContrast(s.onSurface, s.surface), greaterThanOrEqualTo(4.5));
          expect(
            _wcagContrast(s.onSurfaceVariant, s.surface),
            greaterThanOrEqualTo(4.5),
          );
        },
      );
    });

    test('INV-D07, INV-D08 & INV-D09: WCAG contrast of onFill and accentOnFill', () {
      checkProperty<(int, int)>(
        'onFill picks maximum contrast and accentOnFill guarantees >= 4.5 and is idempotent',
        trials: 500,
        generate: (rng, _) => (Gen.opaqueArgb(rng), Gen.opaqueArgb(rng)),
        shrink: (pair) sync* {
          yield (0xFF808080, pair.$2);
          yield (pair.$1, 0xFF777777);
        },
        format: (v) =>
            'accent=0x${v.$1.toRadixString(16)} surface=0x${v.$2.toRadixString(16)}',
        property: (pair) {
          final accent = Color(pair.$1);
          final surface = Color(pair.$2);

          // INV-D08: onFill maximizes WCAG contrast against black/white.
          final ink = LunaColors.onFill(surface);
          final other =
              ink == LunaColors.pureBlack ? LunaColors.pureWhite : LunaColors.pureBlack;
          expect(
            _wcagContrast(ink, surface),
            greaterThanOrEqualTo(_wcagContrast(other, surface) - 1e-9),
          );
          expect(_wcagContrast(ink, surface), greaterThanOrEqualTo(4.5));

          // INV-D07: accentOnFill guarantees >= 4.5 WCAG contrast.
          final adjusted = LunaColors.accentOnFill(accent, surface);
          final ratio = _wcagContrast(adjusted, surface);
          expect(
            ratio,
            greaterThanOrEqualTo(4.5),
            reason:
                'accentOnFill(0x${pair.$1.toRadixString(16)}, '
                '0x${pair.$2.toRadixString(16)}) = '
                '0x${adjusted.toARGB32().toRadixString(16)} has contrast $ratio < 4.5',
          );

          // INV-D09: idempotence.
          final again = LunaColors.accentOnFill(adjusted, surface);
          expect(again.toARGB32(), adjusted.toARGB32());
        },
      );
    });

    test('INV-D10 & INV-D11: Custom color bitmask isolation & resolver determinism', () {
      checkProperty<(AppearanceConfigDto, Brightness, Color?)>(
        'custom color mask isolates overrides and resolve() is deterministic',
        trials: 200,
        generate: (rng, size) => (
          _genAppearance(rng, size),
          rng.pick(Brightness.values),
          rng.nextBool() ? Color(Gen.opaqueArgb(rng)) : null,
        ),
        property: (input) {
          final (cfg, platform, sysAccent) = input;
          final r1 = LunaThemeResolver.resolve(
            cfg,
            platformBrightness: platform,
            systemAccent: sysAccent,
          );
          final r2 = LunaThemeResolver.resolve(
            cfg,
            platformBrightness: platform,
            systemAccent: sysAccent,
          );
          expect(r1, r2);
          expect(r1.isCustomUserBubble, cfg.isCustomColor(LunaCustomColorBit.userBubble));
          expect(r1.isCustomAiBubble, cfg.isCustomColor(LunaCustomColorBit.aiBubble));
          if (cfg.isCustomColor(LunaCustomColorBit.accent)) {
            expect(r1.accentColor, Color(cfg.accentColor | 0xFF000000));
          } else {
            expect(r1.accentColor, r1.prismScheme.primary);
          }
          if (cfg.isCustomColor(LunaCustomColorBit.homeBg)) {
            expect(r1.homeBackgroundColor, Color(cfg.settingsBgColor | 0xFF000000));
          }
          if (cfg.isCustomColor(LunaCustomColorBit.chatBg)) {
            expect(r1.chatBackgroundColor, Color(cfg.chatBgColor | 0xFF000000));
          }
          if (cfg.isCustomColor(LunaCustomColorBit.userBubble)) {
            expect(r1.userBubbleColor, Color(cfg.userBubbleColor | 0xFF000000));
            expect(r1.userBubbleForeground, LunaColors.onFill(r1.userBubbleColor));
          }
          if (cfg.isCustomColor(LunaCustomColorBit.aiBubble)) {
            expect(r1.aiBubbleColor, Color(cfg.aiBubbleColor | 0xFF000000));
            expect(r1.aiBubbleForeground, LunaColors.onFill(r1.aiBubbleColor));
          }
          if (cfg.parsedSurfaceStyle == LunaSurfaceStyle.standard) {
            expect(r1.isLiquidGlass, isFalse);
          }
        },
      );
    });

    test('INV-D12: Chinese & all locale delegates are complete and non-empty', () async {
      final locales = <Locale>[
        const Locale('zh'),
        const Locale('zh', 'CN'),
        const Locale('zh', 'TW'),
        const Locale('zh', 'HK'),
        const Locale('en'),
        const Locale('en', 'US'),
        const Locale('ja', 'JP'),
      ];
      for (final locale in locales) {
        final hasPrism = lunaLocalizationsDelegates.any(
          (d) => d.type == prism.UiLocalizations && d.isSupported(locale),
        );
        final hasMaterial = lunaLocalizationsDelegates.any(
          (d) => d.type == MaterialLocalizations && d.isSupported(locale),
        );
        final hasWidgets = lunaLocalizationsDelegates.any(
          (d) => d.type == WidgetsLocalizations && d.isSupported(locale),
        );
        expect(hasPrism, isTrue, reason: 'missing prism delegate for $locale');
        expect(hasMaterial, isTrue, reason: 'missing Material delegate for $locale');
        expect(hasWidgets, isTrue, reason: 'missing Widgets delegate for $locale');
        final loaded = await const LunaPrismLocalizationsDelegate().load(locale);
        final all = <String>[
          loaded.back,
          loaded.cancel,
          loaded.clearSearch,
          loaded.close,
          loaded.copy,
          loaded.cut,
          loaded.dialog,
          loaded.hidePassword,
          loaded.more,
          loaded.noSearchResults,
          loaded.paste,
          loaded.reset,
          loaded.search,
          loaded.select,
          loaded.selectAll,
          loaded.showLess,
          loaded.showMore,
          loaded.showPassword,
          loaded.sort,
          loaded.submit,
        ];
        for (final label in all) {
          expect(label.trim(), isNotEmpty);
        }
      }
    });
  });
}
