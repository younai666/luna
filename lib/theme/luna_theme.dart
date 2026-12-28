import 'dart:collection';
import 'dart:ui' as ui show Image;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_appearance.dart';
import 'package:luna/theme/luna_monet.dart';
import 'package:luna/theme/luna_prism.dart' as prism;

enum LunaSurfaceStyle { standard, liquidGlass }

enum LunaMonetSource { wallpaper, system, fallback }

/// Luna's base palette and contrast helpers.
class LunaColors {
  const LunaColors._();

  /// Pure OLED jet black background (zero gradients, zero color banding).
  static const Color pureBlack = Color(0xFF000000);
  static const int defaultBackgroundArgb = 0xFF0D0C0B;
  static const Color defaultBackground = Color(defaultBackgroundArgb);
  static const int warmIvoryArgb = 0xFFF4EBDD;
  static const Color ivoryForeground = Color(0xFF302820);

  /// Crisp clean white typography and minimalist rounded glyphs.
  static const Color primaryText = Color(0xFFF5F5F7);
  static const Color pureWhite = Color(0xFFFFFFFF);

  /// Signature Sakura Pink for the independent send button, cursor, and handle.
  static const Color sakuraPink = Color(0xFFF973A8);

  static const int defaultUserBubbleArgb = 0xFF57388B;
  static const int defaultAiBubbleArgb = 0xFF2C2C30;
  static const Color userBubbleBorder = Color(0x18FFFFFF);
  static const Color aiBubbleBorder = Color(0x26E2EBFF);

  // The WCAG contrast ratios for black and white cross at this luminance.
  static bool isLight(Color fill) => fill.computeLuminance() >= 0.17913;

  static Color onFill(Color fill) => isLight(fill) ? pureBlack : pureWhite;

  static Color accentOnGlass(BuildContext context, Color accent) {
    final surface =
        LunaBackdropStyle.solidColorOf(context) ??
        Theme.of(context).colorScheme.surface;
    return accentOnFill(accent, surface);
  }

  static const int _accentOnFillCacheLimit = 64;
  static final LinkedHashMap<(int, int), Color> _accentOnFillCache =
      LinkedHashMap<(int, int), Color>();

  static Color accentOnFill(Color accent, Color surface) {
    final key = (accent.toARGB32(), surface.toARGB32());
    final Color? cached = _accentOnFillCache.remove(key);
    if (cached != null) {
      _accentOnFillCache[key] = cached;
      return cached;
    }
    final luminance = surface.computeLuminance() + .05;
    bool readable(Color color) {
      final ink = color.computeLuminance() + .05;
      return (ink > luminance ? ink / luminance : luminance / ink) >= 4.5;
    }

    final Color result;
    if (readable(accent)) {
      result = accent;
    } else {
      final ink = onFill(surface);
      var low = 0.0;
      var high = 1.0;
      for (var i = 0; i < 8; i++) {
        final blend = (low + high) / 2;
        if (readable(Color.lerp(accent, ink, blend)!)) {
          high = blend;
        } else {
          low = blend;
        }
      }
      result = Color.lerp(accent, ink, high)!;
    }
    if (_accentOnFillCache.length >= _accentOnFillCacheLimit) {
      _accentOnFillCache.remove(_accentOnFillCache.keys.first);
    }
    _accentOnFillCache[key] = result;
    return result;
  }

  static Color warningOnGlass(BuildContext context) =>
      accentOnGlass(context, Theme.of(context).colorScheme.error);

  static Color bubbleBorder(Color fill, {required bool isUser}) => isLight(fill)
      ? const Color(0x28000000)
      : isUser
      ? userBubbleBorder
      : aiBubbleBorder;
}

enum LunaGlassTone {
  ambient(0.0),
  light(1.0),
  darkOverLight(-1.0);

  const LunaGlassTone(this.shaderValue);

  final double shaderValue;
}

/// Single source of truth for the resolved theme derived from [AppearanceConfigDto],
/// platform brightness, and Android 12+ system Monet seed.
@immutable
class LunaResolvedTheme {
  const LunaResolvedTheme({
    required this.brightness,
    required this.surfaceStyle,
    required this.themeMode,
    required this.pureBlack,
    required this.colorStyle,
    required this.monetEnabled,
    required this.monetSource,
    required this.seedColor,
    required this.prismScheme,
    required this.prismTheme,
    required this.materialTheme,
    required this.accentColor,
    required this.homeBackgroundColor,
    required this.chatBackgroundColor,
    required this.userBubbleColor,
    required this.aiBubbleColor,
    required this.messageFontSize,
    this.isCustomUserBubble = false,
    this.isCustomAiBubble = false,
  });

  final Brightness brightness;
  final LunaSurfaceStyle surfaceStyle;
  final ThemeMode themeMode;
  final bool pureBlack;
  final prism.ColorStyle colorStyle;
  final bool monetEnabled;
  final LunaMonetSource monetSource;
  final Color seedColor;
  final prism.ColorScheme prismScheme;
  final prism.ThemeData prismTheme;
  final ThemeData materialTheme;
  final Color accentColor;
  final Color homeBackgroundColor;
  final Color chatBackgroundColor;
  final Color userBubbleColor;
  final Color aiBubbleColor;
  final double messageFontSize;

  double get messageScale =>
      messageFontSize / lunaDefaultAppearance.messageFontSize;
  // Let padding and corners grow more slowly than the type on narrow screens.
  double get bubbleScale => (1 + messageScale) / 2;
  EdgeInsets get messagePadding =>
      const EdgeInsets.symmetric(horizontal: 16, vertical: 11) * bubbleScale;
  final bool isCustomUserBubble;
  final bool isCustomAiBubble;

  bool get isDark => brightness == Brightness.dark;
  bool get isLiquidGlass => surfaceStyle == LunaSurfaceStyle.liquidGlass;

  Color get userBubbleForeground => isCustomUserBubble
      ? LunaColors.onFill(userBubbleColor)
      : (isDark ? prismScheme.onSurface : prismScheme.onPrimaryFixed);

  Color get aiBubbleForeground => isCustomAiBubble
      ? LunaColors.onFill(aiBubbleColor)
      : prismScheme.onSurface;

  SystemUiOverlayStyle get systemUiOverlayStyle =>
      isDark ? lunaDarkUiOverlayStyle : lunaLightUiOverlayStyle;

  String get monetSourceLabel => switch (monetSource) {
    LunaMonetSource.wallpaper => '壁纸莫奈',
    LunaMonetSource.system => '系统莫奈',
    LunaMonetSource.fallback => '默认樱花粉',
  };

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is LunaResolvedTheme &&
          other.brightness == brightness &&
          other.surfaceStyle == surfaceStyle &&
          other.themeMode == themeMode &&
          other.pureBlack == pureBlack &&
          other.colorStyle == colorStyle &&
          other.monetEnabled == monetEnabled &&
          other.monetSource == monetSource &&
          other.seedColor == seedColor &&
          other.prismScheme == prismScheme &&
          other.accentColor == accentColor &&
          other.homeBackgroundColor == homeBackgroundColor &&
          other.chatBackgroundColor == chatBackgroundColor &&
          other.userBubbleColor == userBubbleColor &&
          other.aiBubbleColor == aiBubbleColor &&
          other.messageFontSize == messageFontSize &&
          other.isCustomUserBubble == isCustomUserBubble &&
          other.isCustomAiBubble == isCustomAiBubble;

  @override
  int get hashCode => Object.hash(
    brightness,
    surfaceStyle,
    themeMode,
    pureBlack,
    colorStyle,
    monetEnabled,
    monetSource,
    seedColor,
    prismScheme,
    accentColor,
    homeBackgroundColor,
    chatBackgroundColor,
    userBubbleColor,
    aiBubbleColor,
    messageFontSize,
    isCustomUserBubble,
    isCustomAiBubble,
  );
}

typedef _SchemeCacheKey = (int, Brightness, prism.ColorStyle, bool);
typedef _CachedSchemeBundle = ({
  prism.ColorScheme scheme,
  prism.ThemeData prismTheme,
});

typedef _ResolvedCacheKey = (
  Brightness,
  LunaSurfaceStyle,
  ThemeMode,
  bool,
  prism.ColorStyle,
  bool,
  LunaMonetSource,
  int,
  int,
  int,
  int,
  int,
  int,
  int,
  bool,
  bool,
);

/// Lightweight LRU-cached theme resolver bridging `prism_ui` and Material 3.
class LunaThemeResolver {
  const LunaThemeResolver._();

  static const int _cacheLimit = 32;
  static final LinkedHashMap<_SchemeCacheKey, _CachedSchemeBundle> _cache =
      LinkedHashMap<_SchemeCacheKey, _CachedSchemeBundle>();
  static final LinkedHashMap<_ResolvedCacheKey, LunaResolvedTheme>
  _resolvedCache = LinkedHashMap<_ResolvedCacheKey, LunaResolvedTheme>();

  static Brightness resolveBrightness(
    ThemeMode mode,
    Brightness platformBrightness,
  ) => switch (mode) {
    ThemeMode.light => Brightness.light,
    ThemeMode.dark => Brightness.dark,
    ThemeMode.system => platformBrightness,
  };

  static ({Color seed, LunaMonetSource source}) resolveSeed(
    AppearanceConfigDto config, {
    Color? systemAccent,
    bool preferChatWallpaper = false,
  }) {
    const fallback = (
      seed: LunaColors.sakuraPink,
      source: LunaMonetSource.fallback,
    );
    if (!config.monetEnabled) return fallback;

    final int primaryWallpaperSeed = preferChatWallpaper
        ? config.chatWallpaperSeed
        : config.homeWallpaperSeed;
    final int secondaryWallpaperSeed = preferChatWallpaper
        ? config.homeWallpaperSeed
        : 0;

    if (primaryWallpaperSeed != 0) {
      return (
        seed: Color(primaryWallpaperSeed | 0xFF000000),
        source: LunaMonetSource.wallpaper,
      );
    }
    if (secondaryWallpaperSeed != 0) {
      return (
        seed: Color(secondaryWallpaperSeed | 0xFF000000),
        source: LunaMonetSource.wallpaper,
      );
    }
    if (systemAccent != null) {
      return (seed: systemAccent, source: LunaMonetSource.system);
    }
    return fallback;
  }

  static _CachedSchemeBundle _cachedScheme(
    Color seedColor,
    Brightness brightness,
    prism.ColorStyle style,
    bool pureBlack,
  ) {
    final bool effectivePureBlack = pureBlack && brightness == Brightness.dark;
    final _SchemeCacheKey key = (
      seedColor.toARGB32(),
      brightness,
      style,
      effectivePureBlack,
    );
    final _CachedSchemeBundle? existing = _cache.remove(key);
    if (existing != null) {
      _cache[key] = existing;
      return existing;
    }
    final prism.ColorScheme baseScheme = prism.seededColorScheme(
      seedColor: seedColor,
      brightness: brightness,
      style: style,
    );
    final prism.ColorScheme scheme = effectivePureBlack
        ? baseScheme.toPureBlack(true).copyWith(
            surface: const Color(0xFF000000),
            surfaceDim: const Color(0xFF000000),
            surfaceContainerLowest: const Color(0xFF000000),
            surfaceContainerLow: const Color(0xFF0E0E0E),
            surfaceContainer: const Color(0xFF141414),
            surfaceContainerHigh: const Color(0xFF1F1F1F),
            surfaceContainerHighest: const Color(0xFF2A2A2A),
            surfaceBright: const Color(0xFF262626),
            outlineVariant: const Color(0xFF2E2E2E),
            onSurface: const Color(0xFFF5F5F5),
            onSurfaceVariant: const Color(0xFFA3A3A3),
          )
        : baseScheme;
    final prism.ThemeData prismTheme = prism.ThemeData(
      colorScheme: scheme,
      elevatedColorScheme: scheme.elevated,
    );
    final _CachedSchemeBundle bundle = (scheme: scheme, prismTheme: prismTheme);
    if (_cache.length >= _cacheLimit) {
      _cache.remove(_cache.keys.first);
    }
    _cache[key] = bundle;
    return bundle;
  }

  static LunaResolvedTheme resolve(
    AppearanceConfigDto config, {
    required Brightness platformBrightness,
    Color? systemAccent,
    bool preferChatWallpaper = false,
    Brightness? brightnessOverride,
  }) {
    final ThemeMode mode = config.parsedThemeMode;
    final Brightness brightness =
        brightnessOverride ?? resolveBrightness(mode, platformBrightness);
    final LunaSurfaceStyle surfaceStyle = config.parsedSurfaceStyle;
    final prism.ColorStyle colorStyle = config.parsedColorStyle;
    final bool pureBlack = config.pureBlack && brightness == Brightness.dark;
    final ({Color seed, LunaMonetSource source}) seedInfo = resolveSeed(
      config,
      systemAccent: systemAccent,
      preferChatWallpaper: preferChatWallpaper,
    );
    final _CachedSchemeBundle bundle = _cachedScheme(
      seedInfo.seed,
      brightness,
      colorStyle,
      pureBlack,
    );
    final prism.ColorScheme scheme = bundle.scheme;
    final Color accent = config.isCustomColor(LunaCustomColorBit.accent)
        ? Color(config.accentColor | 0xFF000000)
        : scheme.primary;
    final Color pageBg = prism.SurfaceLevel.page.colorOf(scheme);
    final Color homeBg = config.isCustomColor(LunaCustomColorBit.homeBg)
        ? Color(config.settingsBgColor | 0xFF000000)
        : pageBg;
    final Color chatBg = config.isCustomColor(LunaCustomColorBit.chatBg)
        ? Color(config.chatBgColor | 0xFF000000)
        : pageBg;
    final bool isCustomUserBubble = config.isCustomColor(
      LunaCustomColorBit.userBubble,
    );
    final bool isCustomAiBubble = config.isCustomColor(
      LunaCustomColorBit.aiBubble,
    );
    final Color userBubble = isCustomUserBubble
        ? Color(config.userBubbleColor | 0xFF000000)
        : scheme.primaryContainer;
    final Color aiBubble = isCustomAiBubble
        ? Color(config.aiBubbleColor | 0xFF000000)
        : (brightness == Brightness.light
              ? scheme.surfaceContainerLowest
              : prism.SurfaceLevel.card.colorOf(scheme));

    final _ResolvedCacheKey resolvedKey = (
      brightness,
      surfaceStyle,
      mode,
      pureBlack,
      colorStyle,
      config.monetEnabled,
      seedInfo.source,
      seedInfo.seed.toARGB32(),
      accent.toARGB32(),
      homeBg.toARGB32(),
      chatBg.toARGB32(),
      userBubble.toARGB32(),
      aiBubble.toARGB32(),
      config.messageFontSize,
      isCustomUserBubble,
      isCustomAiBubble,
    );
    final LunaResolvedTheme? cachedResolved = _resolvedCache.remove(
      resolvedKey,
    );
    if (cachedResolved != null) {
      _resolvedCache[resolvedKey] = cachedResolved;
      return cachedResolved;
    }

    // Apply the accent after palette generation so surfaces keep their tint.
    final prism.ColorScheme accented = accent == scheme.primary
        ? scheme
        : scheme.copyWith(
            primary: accent,
            onPrimary: LunaColors.onFill(accent),
          );
    final prism.ThemeData prismTheme = identical(accented, scheme)
        ? bundle.prismTheme
        : prism.ThemeData(
            colorScheme: accented,
            elevatedColorScheme: accented.elevated,
          );
    final ThemeData materialTheme = buildLunaTheme(
      accentColor: accent,
      colorScheme: _toMaterialColorScheme(accented),
      scaffoldBackgroundColor: homeBg,
    );

    final LunaResolvedTheme resolved = LunaResolvedTheme(
      brightness: brightness,
      surfaceStyle: surfaceStyle,
      themeMode: mode,
      pureBlack: pureBlack,
      colorStyle: colorStyle,
      monetEnabled: config.monetEnabled,
      monetSource: seedInfo.source,
      seedColor: seedInfo.seed,
      prismScheme: accented,
      prismTheme: prismTheme,
      materialTheme: materialTheme,
      accentColor: accent,
      homeBackgroundColor: homeBg,
      chatBackgroundColor: chatBg,
      userBubbleColor: userBubble,
      aiBubbleColor: aiBubble,
      messageFontSize: config.messageFontSize.toDouble(),
      isCustomUserBubble: isCustomUserBubble,
      isCustomAiBubble: isCustomAiBubble,
    );
    if (_resolvedCache.length >= _cacheLimit) {
      _resolvedCache.remove(_resolvedCache.keys.first);
    }
    _resolvedCache[resolvedKey] = resolved;
    return resolved;
  }

  static ColorScheme _toMaterialColorScheme(prism.ColorScheme s) {
    return ColorScheme(
      brightness: s.brightness,
      primary: s.primary,
      onPrimary: s.onPrimary,
      primaryContainer: s.primaryContainer,
      onPrimaryContainer: s.onPrimaryContainer,
      primaryFixed: s.primaryFixed,
      primaryFixedDim: s.primaryFixedDim,
      onPrimaryFixed: s.onPrimaryFixed,
      onPrimaryFixedVariant: s.onPrimaryFixedVariant,
      secondary: s.secondary,
      onSecondary: s.onSecondary,
      secondaryContainer: s.secondaryContainer,
      onSecondaryContainer: s.onSecondaryContainer,
      secondaryFixed: s.secondaryFixed,
      secondaryFixedDim: s.secondaryFixedDim,
      onSecondaryFixed: s.onSecondaryFixed,
      onSecondaryFixedVariant: s.onSecondaryFixedVariant,
      tertiary: s.tertiary,
      onTertiary: s.onTertiary,
      tertiaryContainer: s.tertiaryContainer,
      onTertiaryContainer: s.onTertiaryContainer,
      tertiaryFixed: s.tertiaryFixed,
      tertiaryFixedDim: s.tertiaryFixedDim,
      onTertiaryFixed: s.onTertiaryFixed,
      onTertiaryFixedVariant: s.onTertiaryFixedVariant,
      error: s.error,
      onError: s.onError,
      errorContainer: s.errorContainer,
      onErrorContainer: s.onErrorContainer,
      surface: s.surface,
      onSurface: s.onSurface,
      surfaceDim: s.surfaceDim,
      surfaceBright: s.surfaceBright,
      surfaceContainerLowest: s.surfaceContainerLowest,
      surfaceContainerLow: s.surfaceContainerLow,
      surfaceContainer: s.surfaceContainer,
      surfaceContainerHigh: s.surfaceContainerHigh,
      surfaceContainerHighest: s.surfaceContainerHighest,
      onSurfaceVariant: s.onSurfaceVariant,
      outline: s.outline,
      outlineVariant: s.outlineVariant,
      shadow: s.shadow,
      scrim: s.scrim,
      inverseSurface: s.inverseSurface,
      onInverseSurface: s.onInverseSurface,
      inversePrimary: s.inversePrimary,
      surfaceTint: s.surfaceTint,
    );
  }

  /// Resolves a preview [prism.ColorScheme] without touching app state.
  static prism.ColorScheme previewScheme({
    required Color seedColor,
    required Brightness brightness,
    required prism.ColorStyle style,
    bool pureBlack = false,
  }) => _cachedScheme(seedColor, brightness, style, pureBlack).scheme;
}

class LunaThemeScope extends InheritedWidget {
  const LunaThemeScope({
    super.key,
    required this.resolved,
    required super.child,
  });

  final LunaResolvedTheme resolved;

  static LunaResolvedTheme? maybeOf(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<LunaThemeScope>()?.resolved;

  static LunaResolvedTheme of(BuildContext context) {
    final LunaResolvedTheme? scoped = maybeOf(context);
    if (scoped != null) return scoped;
    return LunaThemeResolver.resolve(
      LunaRustBridge.appearanceConfig.value,
      platformBrightness: MediaQuery.platformBrightnessOf(context),
      systemAccent: LunaMonetService.systemAccent.value,
    );
  }

  static LunaSurfaceStyle surfaceStyleOf(BuildContext context) =>
      maybeOf(context)?.surfaceStyle ??
      LunaRustBridge.appearanceConfig.value.parsedSurfaceStyle;

  @override
  bool updateShouldNotify(LunaThemeScope oldWidget) =>
      resolved != oldWidget.resolved;
}

/// Mounts `prism_ui` theme, measure, view, surface, and cross-fade scopes under
/// a [MaterialApp] so existing Material screens and `prism_ui` components share
/// one dynamic palette and smooth zero-flicker transitions.
class LunaPrismHost extends StatelessWidget {
  const LunaPrismHost({
    super.key,
    required this.resolved,
    required this.child,
  });

  final LunaResolvedTheme resolved;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final Size size = MediaQuery.sizeOf(context);
    final double textScale = MediaQuery.textScalerOf(context).scale(1.0);
    return LunaThemeScope(
      resolved: resolved,
      child: prism.Theme(
        data: resolved.prismTheme,
        child: LunaThemeCrossFade(
          surfaceStyle: resolved.surfaceStyle,
          prismTheme: resolved.prismTheme,
          child: prism.ViewScope(
            size: size,
            isMobile: size.width < 600,
            child: prism.MeasureScope(
              measure: prism.Measure.of(context, textScale),
              child: prism.LiquidGlassScope(
                enabled: false,
                child: prism.SurfaceScope(
                  level: prism.SurfaceLevel.page,
                  child: AnnotatedRegion<SystemUiOverlayStyle>(
                    value: resolved.systemUiOverlayStyle,
                    child: child,
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Unified single-layer cross-fade matching `prism_ui`'s [prism.ThemeCrossFade]
/// (`kThemeAnimationDuration`, premultiplied `dstOut` + `plus`) for both
/// `prism.ThemeData` and `standard` ↔ `liquid_glass` changes, while guarding
/// against zero-sized layers during cold-start viewport initialization.
class LunaThemeCrossFade extends StatefulWidget {
  const LunaThemeCrossFade({
    super.key,
    required this.surfaceStyle,
    required this.prismTheme,
    required this.child,
  });

  final LunaSurfaceStyle surfaceStyle;
  final prism.ThemeData prismTheme;
  final Widget child;

  @override
  State<LunaThemeCrossFade> createState() => _LunaThemeCrossFadeState();
}

class _LunaThemeCrossFadeState extends State<LunaThemeCrossFade>
    with SingleTickerProviderStateMixin {
  late final AnimationController _controller = AnimationController(
    vsync: this,
    duration: prism.kThemeAnimationDuration,
  )..addStatusListener(_handleStatus);
  final GlobalKey _layerKey = GlobalKey();
  ui.Image? _snapshot;
  Size? _snapshotSize;

  @override
  void didUpdateWidget(covariant LunaThemeCrossFade oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.prismTheme.colorScheme != widget.prismTheme.colorScheme ||
        oldWidget.surfaceStyle != widget.surfaceStyle) {
      _capture();
    }
  }

  void _capture() {
    if (MediaQuery.disableAnimationsOf(context)) return;
    switch (WidgetsBinding.instance.lifecycleState) {
      case AppLifecycleState.hidden ||
          AppLifecycleState.paused ||
          AppLifecycleState.detached:
        return;
      case _:
    }
    final RenderObject? ro = _layerKey.currentContext?.findRenderObject();
    if (ro is! _RenderSurfaceCrossFade) return;
    final ui.Image? image = ro.capture(MediaQuery.devicePixelRatioOf(context));
    if (image == null) return;
    _snapshot?.dispose();
    _snapshot = image;
    _snapshotSize = ro.size;
    _controller.forward(from: 0);
  }

  void _handleStatus(AnimationStatus status) {
    if (status == AnimationStatus.completed) {
      setState(_drop);
    }
  }

  void _drop() {
    _snapshot?.dispose();
    _snapshot = null;
    _snapshotSize = null;
  }

  @override
  void dispose() {
    _controller.dispose();
    _drop();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return _SurfaceCrossFadeLayer(
      key: _layerKey,
      snapshot: _snapshot,
      snapshotSize: _snapshotSize,
      progress: _controller,
      child: RepaintBoundary(child: widget.child),
    );
  }
}

class _SurfaceCrossFadeLayer extends SingleChildRenderObjectWidget {
  const _SurfaceCrossFadeLayer({
    super.key,
    required this.snapshot,
    required this.snapshotSize,
    required this.progress,
    super.child,
  });

  final ui.Image? snapshot;
  final Size? snapshotSize;
  final Animation<double> progress;

  @override
  RenderObject createRenderObject(BuildContext context) =>
      _RenderSurfaceCrossFade(snapshot, snapshotSize, progress);

  @override
  void updateRenderObject(
    BuildContext context,
    _RenderSurfaceCrossFade renderObject,
  ) {
    renderObject
      ..snapshot = snapshot
      ..snapshotSize = snapshotSize
      ..progress = progress;
  }
}

class _RenderSurfaceCrossFade extends RenderProxyBox {
  _RenderSurfaceCrossFade(this._snapshot, this._snapshotSize, this._progress);

  @override
  bool get isRepaintBoundary => true;

  ui.Image? _snapshot;
  set snapshot(ui.Image? value) {
    if (identical(value, _snapshot)) return;
    _snapshot = value;
    markNeedsPaint();
  }

  Size? _snapshotSize;
  set snapshotSize(Size? value) {
    _snapshotSize = value;
  }

  Animation<double> _progress;
  set progress(Animation<double> value) {
    if (identical(value, _progress)) return;
    if (attached) {
      _progress.removeListener(markNeedsPaint);
      value.addListener(markNeedsPaint);
    }
    _progress = value;
    markNeedsPaint();
  }

  ui.Image? capture(double pixelRatio) {
    final ContainerLayer? currentLayer = layer;
    if (!attached ||
        !hasSize ||
        size.isEmpty ||
        pixelRatio <= 0 ||
        (size.width * pixelRatio).round() <= 0 ||
        (size.height * pixelRatio).round() <= 0 ||
        currentLayer is! OffsetLayer) {
      return null;
    }
    return currentLayer.toImageSync(Offset.zero & size, pixelRatio: pixelRatio);
  }

  @override
  void attach(PipelineOwner owner) {
    super.attach(owner);
    _progress.addListener(markNeedsPaint);
  }

  @override
  void detach() {
    _progress.removeListener(markNeedsPaint);
    super.detach();
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    super.paint(context, offset);
    final ui.Image? image = _snapshot;
    final double weight = 1 - _progress.value;
    if (image == null || weight <= 0 || _snapshotSize != size) return;
    final Rect rect = offset & size;
    final Color fade = Color.fromRGBO(0, 0, 0, weight);
    context.canvas
      ..drawRect(
        rect,
        Paint()
          ..blendMode = BlendMode.dstOut
          ..color = fade,
      )
      ..drawImageRect(
        image,
        Rect.fromLTWH(0, 0, image.width.toDouble(), image.height.toDouble()),
        rect,
        Paint()
          ..blendMode = BlendMode.plus
          ..color = fade
          ..filterQuality = FilterQuality.low,
      );
  }
}

class LunaBackdropStyle extends InheritedWidget {
  const LunaBackdropStyle({
    super.key,
    required this.solidColor,
    this.adaptiveGlass = true,
    this.lightWallpaper = false,
    required super.child,
  });

  final Color? solidColor;

  /// Opted-in surfaces use adaptive foregrounds. Existing fixed-light content
  /// needs a dark glass tint when displayed over a light canvas.
  final bool adaptiveGlass;
  final bool lightWallpaper;

  static List<Shadow>? wallpaperShadowsOf(BuildContext context) {
    final style = context
        .dependOnInheritedWidgetOfExactType<LunaBackdropStyle>();
    if (style == null || style.solidColor != null) return null;
    return style.lightWallpaper
        ? const [Shadow(color: Color(0xCCFFFFFF), blurRadius: 4)]
        : const [Shadow(color: Color(0xCC000000), blurRadius: 4)];
  }

  static Color? solidColorOf(BuildContext context) => context
      .dependOnInheritedWidgetOfExactType<LunaBackdropStyle>()
      ?.solidColor;

  static bool hasWallpaperOf(BuildContext context) {
    final LunaBackdropStyle? style = context
        .dependOnInheritedWidgetOfExactType<LunaBackdropStyle>();
    return style != null && style.solidColor == null;
  }

  static LunaGlassTone glassToneOf(BuildContext context) {
    final style = context
        .dependOnInheritedWidgetOfExactType<LunaBackdropStyle>();
    if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
        LunaThemeScope.maybeOf(context) != null) {
      return prism.Theme.of(context).colorScheme.brightness == Brightness.light
          ? LunaGlassTone.light
          : LunaGlassTone.ambient;
    }
    final color = style?.solidColor;
    if (color == null) {
      if (style?.lightWallpaper == true) return LunaGlassTone.light;
      if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard) {
        return Theme.of(context).brightness == Brightness.light
            ? LunaGlassTone.light
            : LunaGlassTone.ambient;
      }
      return LunaGlassTone.ambient;
    }
    if (!LunaColors.isLight(color)) {
      return LunaGlassTone.ambient;
    }
    return style!.adaptiveGlass
        ? LunaGlassTone.light
        : LunaGlassTone.darkOverLight;
  }

  static Color glassForegroundOf(BuildContext context) {
    final LunaSurfaceStyle surfaceStyle = LunaThemeScope.surfaceStyleOf(
      context,
    );
    if (surfaceStyle == LunaSurfaceStyle.standard &&
        LunaThemeScope.maybeOf(context) != null) {
      return prism.Theme.of(context).colorScheme.onSurface;
    }
    final LunaGlassTone tone = glassToneOf(context);
    if (surfaceStyle == LunaSurfaceStyle.standard) {
      final ColorScheme scheme = Theme.of(context).colorScheme;
      if (tone == LunaGlassTone.light) {
        return scheme.brightness == Brightness.light
            ? scheme.onSurface
            : LunaColors.ivoryForeground;
      }
      if (tone == LunaGlassTone.ambient &&
          scheme.brightness == Brightness.dark) {
        return scheme.onSurface;
      }
    }
    return tone == LunaGlassTone.light
        ? LunaColors.ivoryForeground
        : LunaColors.pureWhite;
  }

  static Color pageForegroundOf(BuildContext context) {
    final style = context
        .dependOnInheritedWidgetOfExactType<LunaBackdropStyle>();
    final color = style?.solidColor;
    if (color == null) {
      return style?.lightWallpaper == true
          ? LunaColors.ivoryForeground
          : LunaColors.primaryText;
    }
    if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard) {
      final ColorScheme scheme = Theme.of(context).colorScheme;
      final bool lightBg = LunaColors.isLight(color);
      if (lightBg == (scheme.brightness == Brightness.light)) {
        return scheme.onSurface;
      }
    }
    if (color.computeLuminance() >= 0.30) return LunaColors.ivoryForeground;
    return LunaColors.onFill(color);
  }

  @override
  bool updateShouldNotify(LunaBackdropStyle oldWidget) =>
      solidColor != oldWidget.solidColor ||
      lightWallpaper != oldWidget.lightWallpaper ||
      adaptiveGlass != oldWidget.adaptiveGlass;
}

const lunaDarkUiOverlayStyle = SystemUiOverlayStyle(
  statusBarColor: Colors.transparent,
  statusBarIconBrightness: Brightness.light,
  statusBarBrightness: Brightness.dark,
  systemNavigationBarColor: Colors.transparent,
  systemNavigationBarIconBrightness: Brightness.light,
  systemNavigationBarContrastEnforced: false,
);

final lunaLightUiOverlayStyle = lunaDarkUiOverlayStyle.copyWith(
  statusBarIconBrightness: Brightness.dark,
  statusBarBrightness: Brightness.light,
  systemNavigationBarIconBrightness: Brightness.dark,
);

void configureLunaSystemUi() {
  SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
}

TextSelectionThemeData buildLunaTextSelectionTheme(
  Color accentColor,
  Color surface,
) {
  final Color cursor = LunaColors.accentOnFill(accentColor, surface);
  return TextSelectionThemeData(
    cursorColor: cursor,
    selectionColor: cursor.withAlpha(0x45),
    selectionHandleColor: cursor,
  );
}

ThemeData buildLunaTheme({
  Color accentColor = LunaColors.sakuraPink,
  ColorScheme? colorScheme,
  Color? scaffoldBackgroundColor,
}) {
  final ColorScheme effectiveScheme =
      colorScheme ??
      ColorScheme.dark(
        surface: LunaColors.defaultBackground,
        onSurface: LunaColors.primaryText,
        primary: accentColor,
      );
  final Color bg = scaffoldBackgroundColor ?? effectiveScheme.surface;
  final Color selectionSurface = effectiveScheme.brightness == Brightness.light
      ? effectiveScheme.surfaceContainerLowest
      : effectiveScheme.surfaceContainerHigh;
  return ThemeData(
    brightness: effectiveScheme.brightness,
    useMaterial3: true,
    scaffoldBackgroundColor: bg,
    canvasColor: bg,
    colorScheme: effectiveScheme,
    textSelectionTheme: buildLunaTextSelectionTheme(
      accentColor,
      selectionSurface,
    ),
  );
}
