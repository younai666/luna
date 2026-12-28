part of '../luna_cute_controls.dart';

class LunaSettingsPage extends StatelessWidget {
  const LunaSettingsPage({
    super.key,
    required this.screenKey,
    required this.controller,
    required this.header,
    this.children = const [],
    this.buildChildren,
    this.repaint,
    this.isFastTransition,
    this.onBackgroundTap,
    this.bottomPadding = 32,
    this.adaptiveGlass = false,
  }) : slivers = null,
       buildSlivers = null;

  const LunaSettingsPage.slivers({
    super.key,
    required this.screenKey,
    required this.controller,
    required this.header,
    this.slivers = const [],
    this.buildSlivers,
    this.repaint,
    this.isFastTransition,
    this.bottomPadding = 32,
    this.adaptiveGlass = false,
  }) : children = null,
       buildChildren = null,
       onBackgroundTap = null;

  final Key screenKey;
  final ScrollController controller;
  final LunaGlassPageHeader header;
  final List<Widget>? children;
  final List<Widget> Function(BuildContext)? buildChildren;
  final List<Widget>? slivers;
  final List<Widget> Function(BuildContext)? buildSlivers;
  final Listenable? repaint;
  final bool Function()? isFastTransition;
  final VoidCallback? onBackgroundTap;
  final double bottomPadding;
  final bool adaptiveGlass;

  @override
  Widget build(BuildContext context) {
    final safe = MediaQuery.paddingOf(context);
    final padding = EdgeInsets.fromLTRB(
      16 + safe.left,
      safe.top + 82,
      16 + safe.right,
      safe.bottom + bottomPadding,
    );
    return Scaffold(
      key: screenKey,
      backgroundColor: Colors.transparent,
      body: LunaPageBackdrop(
        isChat: false,
        adaptiveGlass: adaptiveGlass,
        child: Stack(
          children: [
            Positioned.fill(
              child: LiquidGlassTransformScope(
                repaint: repaint ?? controller,
                isFastTransition: isFastTransition,
                child: Builder(
                  builder: (context) {
                    final rows = buildChildren?.call(context) ?? children;
                    final list = CustomScrollView(
                      controller: controller,
                      physics: const BouncingScrollPhysics(
                        parent: AlwaysScrollableScrollPhysics(),
                      ),
                      slivers: [
                        SliverPadding(
                          padding: padding,
                          sliver: rows != null
                              ? SliverList.list(children: rows)
                              : SliverMainAxisGroup(
                                  slivers:
                                      buildSlivers?.call(context) ?? slivers!,
                                ),
                        ),
                      ],
                    );
                    return onBackgroundTap == null
                        ? list
                        : GestureDetector(
                            behavior: HitTestBehavior.translucent,
                            onTap: onBackgroundTap,
                            child: list,
                          );
                  },
                ),
              ),
            ),
            Positioned(
              left: safe.left,
              right: safe.right,
              top: 0,
              child: header,
            ),
          ],
        ),
      ),
    );
  }
}

Color lunaSettingsErrorColor(BuildContext context) {
  if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
      LunaThemeScope.maybeOf(context) != null) {
    return prism.Theme.of(context).colorScheme.error;
  }
  return LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light
      ? const Color(0xFF9F2735)
      : const Color(0xFFFFA0AA);
}

LiquidGlassCircleButton lunaSettingsSaveButton({
  required Key key,
  required String semanticsLabel,
  required VoidCallback onTap,
}) => LiquidGlassCircleButton(
  key: key,
  size: 46.0,
  rimIntensity: 0.68,
  rimAngleRad: 0.52,
  rimSpread: 0.06,
  motion: LiquidButtonMotion.composeJelly,
  semanticsLabel: semanticsLabel,
  onTap: onTap,
  child: Builder(
    builder: (context) => LunaGlyph.check(
      size: 20,
      color: LunaBackdropStyle.glassForegroundOf(context),
    ),
  ),
);

/// Renders either the user's custom chat or settings backdrop (solid color or
/// persisted wallpaper image with adaptive chat contrast).
class LunaPageBackdrop extends StatelessWidget {
  const LunaPageBackdrop({
    super.key,
    required this.isChat,
    this.cardId,
    this.adaptiveGlass = false,
    this.preview,
    required this.child,
  });

  final bool isChat;
  final String? cardId;
  final bool adaptiveGlass;
  final AppearanceConfigDto? preview;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final draft = preview;
    if (draft != null) return _buildBackdrop(context, draft, child);
    final roleId = isChat ? cardId : null;
    if (roleId != null) {
      return ListenableBuilder(
        listenable: Listenable.merge(<Listenable>[
          LunaRustBridge.appearanceConfig,
          LunaRustBridge.roleChatBackgrounds,
        ]),
        builder: (context, body) => _buildBackdrop(
          context,
          effectiveChatAppearance(
            LunaRustBridge.appearanceConfig.value,
            LunaRustBridge.roleChatBackgroundFor(roleId),
          ),
          body!,
        ),
        child: child,
      );
    }
    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (context, config, body) =>
          _buildBackdrop(context, config, body!),
      child: child,
    );
  }

  Widget _buildBackdrop(
    BuildContext context,
    AppearanceConfigDto config,
    Widget body,
  ) {
    final Brightness platformBrightness = MediaQuery.platformBrightnessOf(
      context,
    );
    final Color? systemAccent = LunaMonetService.systemAccent.value;
    final LunaResolvedTheme? scoped = LunaThemeScope.maybeOf(context);
    final bool hasChatSeed =
        isChat && config.monetEnabled && config.chatWallpaperSeed != 0;
    final bool hasRoleOverride =
        isChat &&
        cardId != null &&
        LunaRustBridge.roleChatBackgroundFor(cardId!) != null;
    final LunaResolvedTheme baseResolved = preview != null ||
            scoped == null ||
            hasChatSeed ||
            hasRoleOverride
        ? LunaThemeResolver.resolve(
            config,
            platformBrightness: platformBrightness,
            systemAccent: systemAccent,
            preferChatWallpaper: isChat,
          )
        : scoped;
    final Color baseColor = isChat
        ? baseResolved.chatBackgroundColor
        : baseResolved.homeBackgroundColor;
    final imagePath = isChat
        ? config.chatBgImagePath
        : config.settingsBgImagePath;
    return LunaWallpaperAvailability.backdrop(
      path: imagePath,
      sampleOver: isChat ? baseColor : null,
      builder: (context, existingPath, light) {
        final Brightness canvasBrightness = existingPath != null
            ? baseResolved.brightness
            : (LunaColors.isLight(baseColor)
                  ? Brightness.light
                  : Brightness.dark);
        final LunaResolvedTheme effectiveResolved =
            canvasBrightness == baseResolved.brightness
            ? baseResolved
            : LunaThemeResolver.resolve(
                config,
                platformBrightness: platformBrightness,
                systemAccent: systemAccent,
                preferChatWallpaper: isChat,
                brightnessOverride: canvasBrightness,
              );
        final Widget content = _buildBackground(
          context,
          body,
          baseColor: baseColor,
          imagePath: existingPath,
          light: light,
        );
        final Widget surfaced = prism.SurfaceScope(
          level: prism.SurfaceLevel.page,
          child: isChat && preview == null
              ? LunaThemeCrossFade(
                  surfaceStyle: effectiveResolved.surfaceStyle,
                  prismTheme: effectiveResolved.prismTheme,
                  child: content,
                )
              : content,
        );
        final bool flipSelection =
            (isChat || adaptiveGlass) &&
            existingPath != null &&
            light != null &&
            (light.light ? Brightness.light : Brightness.dark) !=
                effectiveResolved.brightness;
        final ThemeData materialTheme = flipSelection
            ? effectiveResolved.materialTheme.copyWith(
                textSelectionTheme: buildLunaTextSelectionTheme(
                  effectiveResolved.accentColor,
                  light.light
                      ? LunaColors.pureWhite
                      : effectiveResolved.prismScheme.surfaceContainerHigh,
                ),
              )
            : effectiveResolved.materialTheme;
        Widget themed = LunaThemeScope(
          resolved: effectiveResolved,
          child: prism.Theme(
            data: effectiveResolved.prismTheme,
            child: scoped != null || preview != null || flipSelection
                ? Theme(data: materialTheme, child: surfaced)
                : surfaced,
          ),
        );
        if (Localizations.of<prism.UiLocalizations>(
              context,
              prism.UiLocalizations,
            ) ==
            null) {
          themed = Localizations.override(
            context: context,
            delegates: lunaLocalizationsDelegates,
            child: themed,
          );
        }
        return themed;
      },
    );
  }

  Widget _buildBackground(
    BuildContext context,
    Widget body, {
    required Color baseColor,
    required String? imagePath,
    required LunaWallpaperLight? light,
  }) {
    final hasImage = imagePath != null;
    final reduceMotion = MediaQuery.disableAnimationsOf(context);
    return AnnotatedRegion<SystemUiOverlayStyle>(
      value: light?.light ?? (!hasImage && LunaColors.isLight(baseColor))
          ? lunaLightUiOverlayStyle
          : lunaDarkUiOverlayStyle,
      child: LunaBackdropStyle(
        solidColor: hasImage ? null : baseColor,
        lightWallpaper: light?.light ?? false,
        adaptiveGlass: isChat || adaptiveGlass,
        child: AnimatedContainer(
          duration: preview == null && !reduceMotion
              ? const Duration(milliseconds: 320)
              : Duration.zero,
          curve: LunaGlassMotion.ease,
          color: baseColor,
          child: Stack(
            fit: StackFit.expand,
            children: <Widget>[
              AnimatedSwitcher(
                duration: reduceMotion
                    ? Duration.zero
                    : const Duration(milliseconds: 340),
                switchInCurve: LunaGlassMotion.ease,
                switchOutCurve: LunaGlassMotion.ease,
                child: hasImage
                    ? Stack(
                        key: ValueKey<String>(imagePath),
                        fit: StackFit.expand,
                        children: <Widget>[
                          LunaCoverFileImage(
                            path: imagePath,
                            errorBuilder: (_, _, _) => const SizedBox.shrink(),
                          ),
                          IgnorePointer(
                            child: light == null
                                ? const ColoredBox(color: Color(0x88000000))
                                : DecoratedBox(
                                    decoration: BoxDecoration(
                                      gradient: light.scrim,
                                    ),
                                  ),
                          ),
                        ],
                      )
                    : const SizedBox.shrink(key: ValueKey<String>('no_bg_img')),
              ),
              body,
            ],
          ),
        ),
      ),
    );
  }
}

/// Delicate symmetrically centered horizontal hairline divider inside grouped
/// Liquid Glass cards (strictly equal left/right margins — never offset right).
class LunaGlassCardDivider extends StatelessWidget {
  const LunaGlassCardDivider({super.key, this.indent = 18.0});

  final double indent;

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
        LunaThemeScope.maybeOf(context) != null;
    final Color dividerColor = isStandard
        ? prism.Theme.of(context).colorScheme.outlineVariant.withValues(
            alpha:
                prism.Theme.of(context).colorScheme.brightness ==
                    Brightness.dark
                ? 0.32
                : 0.42,
          )
        : LunaBackdropStyle.glassForegroundOf(context).withAlpha(0x30);
    return Padding(
      padding: EdgeInsets.only(left: indent, right: 18.0),
      child: Divider(
        height: 1.0,
        thickness: 0.65,
        color: dividerColor,
      ),
    );
  }
}

class LunaSettingsRow extends StatelessWidget {
  const LunaSettingsRow({
    super.key,
    this.rowKey,
    this.icon,
    this.leading,
    required this.title,
    this.titleColor,
    this.subtitle,
    this.trailingText,
    this.wrapValue = false,
    this.wrapTitle = false,
    this.trailing,
    this.highlightValue = false,
    this.verticalPadding = 17,
    this.actions = const [],
    this.showChevron = true,
    this.chevronProgress,
    required this.onTap,
  }) : assert(icon != null || leading != null);

  final Key? rowKey;
  final Widget Function(Color)? icon;
  final Widget? leading;
  final String title;
  final Color? titleColor;
  final String? subtitle;
  final String? trailingText;
  final bool wrapValue;
  final bool wrapTitle;
  final Widget? trailing;
  final bool highlightValue;
  final double verticalPadding;
  final List<Widget> actions;
  final bool showChevron;
  final Animation<double>? chevronProgress;
  final VoidCallback? onTap;

  static const double _actionSize = 40;

  @override
  Widget build(BuildContext context) {
    final value = trailingText?.trim() ?? '';
    final sub = subtitle?.trim() ?? '';
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard &&
        LunaThemeScope.maybeOf(context) != null;
    final prism.ColorScheme? scheme = isStandard
        ? prism.Theme.of(context).colorScheme
        : null;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color secondaryColor = scheme != null
        ? scheme.onSurfaceVariant
        : foreground.withAlpha(0x9E);
    final Color valueColor = highlightValue
        ? (scheme != null ? scheme.primary : foreground)
        : (scheme != null
              ? scheme.onSurfaceVariant
              : foreground.withAlpha(0xB8));
    final Color chevronColor = scheme != null
        ? scheme.onSurfaceVariant.withValues(alpha: 0.72)
        : foreground.withAlpha(0xA8);
    final progress = chevronProgress;
    final chevron = LunaGlyph.chevronRight(
      size: 16.0,
      color: chevronColor,
    );
    final Widget? resolvedLeading = leading;
    final bool hasLeadingSlot =
        resolvedLeading == null ||
        resolvedLeading is! SizedBox ||
        (resolvedLeading.width ?? 0) > 0 ||
        (resolvedLeading.height ?? 0) > 0;

    return prism.PressSurface(
      key: rowKey,
      fill: const Color(0x00000000),
      shape: const RoundedRectangleBorder(),
      inkColor: foreground,
      inert: onTap == null,
      showsHover: onTap != null,
      onPressed: onTap == null
          ? null
          : () {
              HapticFeedback.selectionClick();
              onTap!();
            },
      child: SizedBox(
        width: double.infinity,
        child: Padding(
          padding: EdgeInsets.symmetric(
            horizontal: 18,
            vertical: verticalPadding,
          ),
          child: LayoutBuilder(
            builder: (context, constraints) {
              final double availW = constraints.maxWidth.isFinite
                  ? constraints.maxWidth
                  : 300.0;
              final double trailingMaxW = math.max(
                48.0,
                (availW - _actionSize * actions.length - 120.0) * 0.48,
              );
              final valueStyle = TextStyle(
                color: valueColor,
                fontSize: 13.5,
                fontWeight: highlightValue ? FontWeight.w600 : FontWeight.w400,
              );
              final stackValue =
                  wrapValue &&
                  value.isNotEmpty &&
                  measureLunaTextWidth(
                        value,
                        DefaultTextStyle.of(context).style.merge(valueStyle),
                        textScaler: MediaQuery.textScalerOf(context),
                      ) >
                      trailingMaxW;
              return Row(
                mainAxisSize: MainAxisSize.max,
                children: <Widget>[
                  if (hasLeadingSlot) ...[
                    resolvedLeading ??
                        SizedBox(
                          width: 22,
                          child: Center(child: icon!(titleColor ?? foreground)),
                        ),
                    const SizedBox(width: 12),
                  ],
                  Expanded(
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        Text(
                          title,
                          maxLines: wrapTitle ? null : 1,
                          overflow: wrapTitle
                              ? TextOverflow.clip
                              : TextOverflow.ellipsis,
                          style: TextStyle(
                            color: titleColor ?? foreground,
                            fontSize: 15.5,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                        if (stackValue) ...[
                          const SizedBox(height: 2),
                          Text(value, style: valueStyle, softWrap: true),
                        ],
                        if (sub.isNotEmpty) ...[
                          const SizedBox(height: 2),
                          Text(
                            sub,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              color: secondaryColor,
                              fontSize: 12.5,
                            ),
                          ),
                        ],
                      ],
                    ),
                  ),
                  if (actions.isNotEmpty) ...[
                    const SizedBox(width: 4),
                    for (final action in actions)
                      SizedBox.square(dimension: _actionSize, child: action),
                  ],
                  if (value.isNotEmpty && !stackValue) ...[
                    const SizedBox(width: 8),
                    ConstrainedBox(
                      constraints: BoxConstraints(maxWidth: trailingMaxW),
                      child: Text(
                        value,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        textAlign: TextAlign.end,
                        style: valueStyle,
                      ),
                    ),
                  ],
                  if (showChevron) ...[
                    const SizedBox(width: 6),
                    if (progress == null)
                      chevron
                    else
                      RotationTransition(
                        turns: progress.drive(Tween(begin: 0.0, end: .25)),
                        child: chevron,
                      ),
                  ],
                  ?trailing,
                ],
              );
            },
          ),
        ),
      ),
    );
  }
}
