part of '../appearance_screen.dart';

class _ThemeModeGrid extends StatelessWidget {
  const _ThemeModeGrid({
    required this.selected,
    required this.seedColor,
    required this.colorStyle,
    required this.pureBlack,
    required this.onSelected,
  });

  final ThemeMode selected;
  final Color seedColor;
  final prism.ColorStyle colorStyle;
  final bool pureBlack;
  final ValueChanged<ThemeMode> onSelected;

  @override
  Widget build(BuildContext context) {
    final prism.ColorScheme lightScheme = LunaThemeResolver.previewScheme(
      seedColor: seedColor,
      brightness: Brightness.light,
      style: colorStyle,
    );
    final prism.ColorScheme darkScheme = LunaThemeResolver.previewScheme(
      seedColor: seedColor,
      brightness: Brightness.dark,
      style: colorStyle,
      pureBlack: pureBlack,
    );
    final items = <(ThemeMode, String, Key, prism_icons.Glyph)>[
      (
        ThemeMode.system,
        '跟随系统',
        AppearanceScreen.themeModeSystemKey,
        LunaGlyphs.autoTheme,
      ),
      (
        ThemeMode.light,
        '浅色',
        AppearanceScreen.themeModeLightKey,
        LunaGlyphs.sun,
      ),
      (
        ThemeMode.dark,
        '深色',
        AppearanceScreen.themeModeDarkKey,
        LunaGlyphs.moon,
      ),
    ];
    return Row(
      children: <Widget>[
        for (int i = 0; i < items.length; i++) ...[
          if (i > 0) const SizedBox(width: 10),
          Expanded(
            child: _ThemeModeCard(
              key: items[i].$3,
              mode: items[i].$1,
              label: items[i].$2,
              glyph: items[i].$4,
              selected: selected == items[i].$1,
              lightScheme: lightScheme,
              darkScheme: darkScheme,
              onTap: () => onSelected(items[i].$1),
            ),
          ),
        ],
      ],
    );
  }
}

class _ThemeModeCard extends StatelessWidget {
  const _ThemeModeCard({
    super.key,
    required this.mode,
    required this.label,
    required this.glyph,
    required this.selected,
    required this.lightScheme,
    required this.darkScheme,
    required this.onTap,
  });

  final ThemeMode mode;
  final String label;
  final prism_icons.Glyph glyph;
  final bool selected;
  final prism.ColorScheme lightScheme;
  final prism.ColorScheme darkScheme;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final Duration motion = context.motionDuration(prism.midDuration);
    final prism.ColorScheme activeScheme = prism.Theme.of(context).colorScheme;
    final Color cardFill = LunaSurface.tonalFillOf(context);
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color activeTint = selected
        ? LunaColors.accentOnFill(activeScheme.primary, cardFill)
        : foreground;
    return LunaSurface(
      borderRadius: prism.AppCorner.lg,
      selected: selected,
      padding: const EdgeInsets.fromLTRB(7, 7, 7, 8),
      semanticsLabel: '主题模式 · $label',
      onTap: onTap,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          SizedBox(
            height: 46,
            width: double.infinity,
            child: ClipPath(
              clipper: ShapeBorderClipper(shape: prism.AppShape.all(12)),
              child: switch (mode) {
                ThemeMode.light => _MiniUiThumbnail(scheme: lightScheme),
                ThemeMode.dark => _MiniUiThumbnail(scheme: darkScheme),
                ThemeMode.system => Row(
                  children: <Widget>[
                    Expanded(child: _MiniUiThumbnail(scheme: lightScheme)),
                    Expanded(child: _MiniUiThumbnail(scheme: darkScheme)),
                  ],
                ),
              },
            ),
          ),
          const SizedBox(height: 8),
          Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: <Widget>[
              TweenAnimationBuilder<Color?>(
                duration: motion,
                curve: Curves.fastOutSlowIn,
                tween: ColorTween(end: activeTint),
                builder: (_, Color? animatedColor, _) => IconTheme(
                  data: IconThemeData(
                    size: 14,
                    color: animatedColor ?? activeTint,
                  ),
                  child: LunaAnimatedGlyph(
                    glyph: glyph,
                    filled: selected,
                  ),
                ),
              ),
              const SizedBox(width: 4),
              Flexible(
                child: AnimatedDefaultTextStyle(
                  duration: motion,
                  curve: Curves.fastOutSlowIn,
                  style: TextStyle(
                    fontSize: 12.5,
                    fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
                    color: activeTint,
                  ),
                  child: Text(
                    label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _MiniUiThumbnail extends StatelessWidget {
  const _MiniUiThumbnail({required this.scheme});

  final prism.ColorScheme scheme;

  @override
  Widget build(BuildContext context) {
    final Duration motion = context.motionDuration(prism.midDuration);
    return AnimatedContainer(
      duration: motion,
      curve: Curves.fastOutSlowIn,
      color: prism.SurfaceLevel.page.colorOf(scheme),
      child: Padding(
        padding: const EdgeInsets.all(6),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          mainAxisAlignment: MainAxisAlignment.spaceBetween,
          children: <Widget>[
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: <Widget>[
                AnimatedContainer(
                  duration: motion,
                  curve: Curves.fastOutSlowIn,
                  width: 24,
                  height: 9,
                  decoration: BoxDecoration(
                    color: scheme.primary,
                    borderRadius: BorderRadius.circular(5),
                  ),
                ),
              ],
            ),
            Row(
              mainAxisAlignment: MainAxisAlignment.start,
              children: <Widget>[
                AnimatedContainer(
                  duration: motion,
                  curve: Curves.fastOutSlowIn,
                  width: 30,
                  height: 9,
                  decoration: BoxDecoration(
                    color: prism.SurfaceLevel.card.colorOf(scheme),
                    borderRadius: BorderRadius.circular(5),
                  ),
                ),
              ],
            ),
            AnimatedContainer(
              duration: motion,
              curve: Curves.fastOutSlowIn,
              height: 10,
              decoration: BoxDecoration(
                color: prism.SurfaceLevel.floatingOf(scheme).colorOf(scheme),
                borderRadius: BorderRadius.circular(5),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _SurfaceStyleRow extends StatelessWidget {
  const _SurfaceStyleRow({
    required this.selected,
    required this.onSelected,
  });

  final LunaSurfaceStyle selected;
  final ValueChanged<LunaSurfaceStyle> onSelected;

  @override
  Widget build(BuildContext context) {
    return Row(
      children: <Widget>[
        Expanded(
          child: _SurfaceStyleCard(
            key: AppearanceScreen.surfaceStandardKey,
            title: '标准',
            selected: selected == LunaSurfaceStyle.standard,
            isLiquidGlass: false,
            onTap: () => onSelected(LunaSurfaceStyle.standard),
          ),
        ),
        const SizedBox(width: 10),
        Expanded(
          child: _SurfaceStyleCard(
            key: AppearanceScreen.surfaceLiquidGlassKey,
            title: '液态玻璃',
            selected: selected == LunaSurfaceStyle.liquidGlass,
            isLiquidGlass: true,
            onTap: () => onSelected(LunaSurfaceStyle.liquidGlass),
          ),
        ),
      ],
    );
  }
}

class _SurfaceStyleCard extends StatelessWidget {
  const _SurfaceStyleCard({
    super.key,
    required this.title,
    required this.selected,
    required this.isLiquidGlass,
    required this.onTap,
  });

  final String title;
  final bool selected;
  final bool isLiquidGlass;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final Duration motion = context.motionDuration(prism.midDuration);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color cardFill = LunaSurface.tonalFillOf(context);
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color selectedTint = LunaColors.accentOnFill(
      scheme.primary,
      cardFill,
    );
    return LunaSurface(
      borderRadius: prism.AppCorner.lg,
      selected: selected,
      padding: const EdgeInsets.fromLTRB(9, 9, 9, 9),
      semanticsLabel: '材质风格 · $title',
      onTap: onTap,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          SizedBox(
            height: 36,
            width: double.infinity,
            child: ClipPath(
              clipper: ShapeBorderClipper(shape: prism.AppShape.all(11)),
              child: isLiquidGlass
                  ? AnimatedContainer(
                      duration: motion,
                      curve: Curves.fastOutSlowIn,
                      decoration: BoxDecoration(
                        gradient: LinearGradient(
                          begin: Alignment.topLeft,
                          end: Alignment.bottomRight,
                          colors: <Color>[
                            scheme.primary.withValues(alpha: 0.36),
                            scheme.tertiary.withValues(alpha: 0.24),
                            prism.SurfaceLevel.card.colorOf(scheme),
                          ],
                        ),
                      ),
                      child: Center(
                        child: Container(
                          width: 60,
                          height: 18,
                          decoration: BoxDecoration(
                            color: Colors.white.withValues(alpha: 0.22),
                            borderRadius: BorderRadius.circular(9),
                            border: Border.all(
                              color: Colors.white.withValues(alpha: 0.55),
                              width: 1.0,
                            ),
                          ),
                        ),
                      ),
                    )
                  : AnimatedContainer(
                      duration: motion,
                      curve: Curves.fastOutSlowIn,
                      color: prism.SurfaceLevel.page.colorOf(scheme),
                      child: Center(
                        child: AnimatedContainer(
                          duration: motion,
                          curve: Curves.fastOutSlowIn,
                          width: 60,
                          height: 18,
                          decoration: ShapeDecoration(
                            color: scheme.primaryContainer,
                            shape: prism.AppShape.all(9),
                          ),
                        ),
                      ),
                    ),
            ),
          ),
          const SizedBox(height: 8),
          Row(
            children: <Widget>[
              Expanded(
                child: AnimatedDefaultTextStyle(
                  duration: motion,
                  curve: Curves.fastOutSlowIn,
                  style: TextStyle(
                    fontSize: 13.5,
                    fontWeight: FontWeight.w600,
                    color: selected ? selectedTint : foreground,
                  ),
                  child: Text(
                    title,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ),
              SizedBox(
                width: 18,
                height: 18,
                child: prism.FadeScaleBox(
                  child: selected
                      ? const prism.SelectionBadge(
                          key: ValueKey<bool>(true),
                          size: 18,
                          tonal: true,
                        )
                      : const SizedBox.shrink(key: ValueKey<bool>(false)),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _MessageSizeRow extends StatelessWidget {
  const _MessageSizeRow({
    required this.size,
    required this.onChanged,
    required this.onEnd,
  });

  final int size;
  final ValueChanged<int> onChanged;
  final ValueChanged<int> onEnd;

  @override
  Widget build(BuildContext context) {
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    final accent = LunaColors.accentOnGlass(
      context,
      LunaThemeScope.of(context).accentColor,
    );
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 6, 16, 6),
      child: Row(
        children: [
          LunaGlyph.chatTab(size: 20, color: foreground),
          const SizedBox(width: 12),
          Text(
            '消息字号',
            style: TextStyle(
              color: foreground,
              fontSize: 15,
              fontWeight: FontWeight.w600,
            ),
          ),
          Expanded(
            child: Semantics(
              label: '消息字号',
              child: SliderTheme(
                data: SliderTheme.of(context).copyWith(
                  trackHeight: 4,
                  thumbShape: const RoundSliderThumbShape(
                    enabledThumbRadius: 8,
                  ),
                  showValueIndicator: ShowValueIndicator.never,
                ),
                child: Slider(
                  key: AppearanceScreen.messageSizeKey,
                  activeColor: accent,
                  inactiveColor: foreground.withValues(alpha: 0.16),
                  min: 12,
                  max: 22,
                  divisions: 10,
                  value: size.toDouble(),
                  semanticFormatterCallback: (value) => '${value.round()}',
                  onChanged: (value) => onChanged(value.round()),
                  onChangeEnd: (value) => onEnd(value.round()),
                ),
              ),
            ),
          ),
          Text(
            '$size',
            style: TextStyle(
              color: foreground,
              fontSize: 15,
              fontFeatures: const [FontFeature.tabularFigures()],
            ),
          ),
        ],
      ),
    );
  }
}

class _ThemeToggleRow extends StatelessWidget {
  const _ThemeToggleRow({
    required this.switchKey,
    required this.glyph,
    required this.title,
    required this.value,
    required this.onChanged,
    this.sourceLabel,
    this.badgeColor,
  });

  final Key switchKey;
  final prism_icons.Glyph glyph;
  final String title;
  final bool value;
  final ValueChanged<bool> onChanged;
  final String? sourceLabel;
  final Color? badgeColor;

  @override
  Widget build(BuildContext context) {
    final Duration motion = context.motionDuration(prism.midDuration);
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final bool hasSource = sourceLabel != null;
    return prism.PressSurface(
      fill: Colors.transparent,
      shape: prism.AppShape.xl,
      padding: const EdgeInsets.fromLTRB(16, 11, 12, 11),
      onPressed: () {
        HapticFeedback.selectionClick();
        onChanged(!value);
      },
      child: Row(
        children: <Widget>[
          LunaSmoothGlyphIcon(glyph, size: 20, color: foreground),
          const SizedBox(width: 12),
          Expanded(
            child: Text(
              title,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                color: foreground,
                fontSize: 15,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          AnimatedSize(
            duration: motion,
            curve: Curves.fastOutSlowIn,
            alignment: Alignment.centerRight,
            child: AnimatedOpacity(
              duration: motion,
              opacity: hasSource ? 1.0 : 0.0,
              child: hasSource
                  ? Padding(
                      padding: const EdgeInsets.only(right: 10),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          if (badgeColor != null) ...[
                            AnimatedContainer(
                              duration: motion,
                              curve: Curves.fastOutSlowIn,
                              width: 8,
                              height: 8,
                              decoration: BoxDecoration(
                                color: badgeColor,
                                shape: BoxShape.circle,
                                border: Border.all(
                                  color: foreground.withValues(alpha: 0.22),
                                  width: 0.6,
                                ),
                              ),
                            ),
                            const SizedBox(width: 5),
                          ],
                          prism.FadeBox(
                            child: Text(
                              sourceLabel!,
                              key: ValueKey<String>(sourceLabel!),
                              style: TextStyle(
                                color: foreground.withValues(alpha: 0.62),
                                fontSize: 12.5,
                                fontWeight: FontWeight.w500,
                              ),
                            ),
                          ),
                        ],
                      ),
                    )
                  : const SizedBox.shrink(),
            ),
          ),
          LunaPrismSwitch(
            key: switchKey,
            value: value,
            semanticLabel: title,
            onChanged: onChanged,
          ),
        ],
      ),
    );
  }
}
