part of '../appearance_screen.dart';

class _ColorStyleRow extends StatelessWidget {
  const _ColorStyleRow({required this.value, required this.onSelected});

  final prism.ColorStyle value;
  final ValueChanged<prism.ColorStyle> onSelected;

  @override
  Widget build(BuildContext context) {
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 10, 14, 10),
      child: Row(
        children: <Widget>[
          LunaSmoothGlyphIcon(
            LunaGlyphs.appearance,
            size: 20,
            color: foreground,
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Text(
              '色系风格',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                color: foreground,
                fontSize: 15,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
          const SizedBox(width: 8),
          LunaPrismOptionButton<prism.ColorStyle>(
            buttonKey: AppearanceScreen.colorStyleButtonKey,
            value: value,
            choices: _colorStyleChoices,
            semanticsLabel: '色系风格',
            onSelected: onSelected,
          ),
        ],
      ),
    );
  }
}

class _ThemeColorRow extends StatelessWidget {
  const _ThemeColorRow({
    required this.field,
    required this.selectedColor,
    required this.isCustomOverride,
    required this.hasImage,
    required this.previewing,
    required this.onSwatch,
    this.followLabel,
    this.onFollowAuto,
    this.imageButtonKey,
    this.onPickImage,
    this.onClearImage,
    this.onPalette,
  });

  final _ColorField field;
  final int selectedColor;
  final bool isCustomOverride;
  final bool hasImage;
  final bool previewing;
  final String? followLabel;
  final VoidCallback? onFollowAuto;
  final Key? imageButtonKey;
  final VoidCallback? onPickImage;
  final VoidCallback? onClearImage;
  final ValueChanged<int> onSwatch;
  final ValueChanged<BuildContext>? onPalette;

  @override
  Widget build(BuildContext context) {
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color rowSurface = context.surfaceLevel.colorOf(scheme);
    final Color pillSurface = context.raisedSurfaceLevel.colorOf(scheme);
    final Color readableRing = LunaColors.accentOnFill(
      scheme.primary,
      rowSurface,
    );
    final Color readablePillAccent = LunaColors.accentOnFill(
      scheme.primary,
      pillSurface,
    );
    final bool customSelected =
        !hasImage &&
        isCustomOverride &&
        (previewing ||
            !field.swatches.any((swatch) => swatch.argb == selectedColor));
    final bool isBackground = imageButtonKey != null;
    final Widget glyph = switch (field) {
      _ColorField.accent => LunaGlyph.sparkleStar(size: 19, color: foreground),
      _ColorField.chatBackground || _ColorField.homeBackground =>
        LunaGlyph.photo(size: 19, color: foreground),
      _ => LunaGlyph.bubble(size: 19, color: foreground),
    };

    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 12, 12, 13),
      child: Material(
        type: MaterialType.transparency,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Row(
              children: <Widget>[
                glyph,
                const SizedBox(width: 10),
                Expanded(
                  child: Text(
                    field.title,
                    style: TextStyle(
                      color: foreground,
                      fontSize: 15,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
                AnimatedSize(
                  duration: context.motionDuration(prism.midDuration),
                  curve: Curves.fastOutSlowIn,
                  alignment: Alignment.centerRight,
                  child: prism.FadeScaleBox(
                    child: followLabel != null && onFollowAuto != null
                        ? Padding(
                            key: ValueKey<String>(followLabel!),
                            padding: const EdgeInsets.only(right: 6),
                            child: prism.PressSurface(
                              key: ValueKey('${field.name}_follow_auto'),
                              fill: scheme.primaryContainer,
                              shape: prism.AppShape.full,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 10,
                                vertical: 5,
                              ),
                              onPressed: onFollowAuto,
                              child: Text(
                                followLabel!,
                                style: TextStyle(
                                  color: scheme.onPrimaryContainer,
                                  fontSize: 12,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                            ),
                          )
                        : const SizedBox.shrink(
                            key: ValueKey<String>('no_follow_auto'),
                          ),
                  ),
                ),
                if (isBackground) ...[
                  AnimatedSize(
                    duration: context.motionDuration(prism.midDuration),
                    curve: Curves.fastOutSlowIn,
                    alignment: Alignment.centerRight,
                    child: prism.FadeScaleBox(
                      child: hasImage
                          ? Padding(
                              key: const ValueKey<bool>(true),
                              padding: const EdgeInsets.only(right: 6),
                              child: Semantics(
                                button: true,
                                label: '移除${field.title}图片',
                                child: prism.PressSurface(
                                  fill: context.raisedSurfaceLevel.colorOf(
                                    scheme,
                                  ),
                                  shape: const CircleBorder(),
                                  padding: const EdgeInsets.all(7),
                                  onPressed: onClearImage,
                                  child: LunaGlyph.trash(
                                    size: 16,
                                    color: foreground,
                                  ),
                                ),
                              ),
                            )
                          : const SizedBox.shrink(
                              key: ValueKey<bool>(false),
                            ),
                    ),
                  ),
                  prism.PressSurface(
                    key: imageButtonKey,
                    fill: pillSurface,
                    shape: prism.AppShape.full,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 11,
                      vertical: 6,
                    ),
                    onPressed: onPickImage,
                    child: prism.FadeBox(
                      child: Text(
                        hasImage ? '更换图片' : '相册图片',
                        key: ValueKey<bool>(hasImage),
                        style: TextStyle(
                          color: readablePillAccent,
                          fontSize: 12.5,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                  ),
                ],
              ],
            ),
            if (!isBackground) const SizedBox(height: 8),
            Wrap(
              spacing: isBackground ? 9 : 6,
              runSpacing: 6,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: <Widget>[
                for (final swatch in field.swatches)
                  _ColorChoice(
                    key: ValueKey('${field.name}_${swatch.argb}'),
                    label: '${field.title} · ${swatch.label}',
                    foreground: foreground,
                    ringColor: readableRing,
                    selected:
                        !hasImage &&
                        isCustomOverride &&
                        !previewing &&
                        selectedColor == swatch.argb,
                    fill: Color(swatch.argb),
                    onTap: () => onSwatch(swatch.argb),
                  ),
                if (onPalette != null)
                  Builder(
                    builder: (BuildContext anchor) => _ColorChoice(
                      key: ValueKey('${field.name}_custom'),
                      label: '自定义${field.title}颜色',
                      foreground: foreground,
                      ringColor: readableRing,
                      selected: customSelected,
                      fill: customSelected ? Color(selectedColor) : null,
                      icon: LunaGlyph.appearance(
                        size: 19,
                        color: customSelected
                            ? LunaColors.onFill(Color(selectedColor))
                            : foreground,
                      ),
                      onTap: () => onPalette!(anchor),
                    ),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _ColorChoice extends StatelessWidget {
  const _ColorChoice({
    super.key,
    required this.label,
    required this.foreground,
    required this.ringColor,
    required this.selected,
    required this.onTap,
    this.fill,
    this.icon,
  });

  final String label;
  final Color foreground;
  final Color ringColor;
  final bool selected;
  final VoidCallback onTap;
  final Color? fill;
  final Widget? icon;

  @override
  Widget build(BuildContext context) {
    final Duration motion = context.motionDuration(prism.midDuration);
    return Semantics(
      label: label,
      button: true,
      selected: selected,
      child: SizedBox.square(
        dimension: 38,
        child: Padding(
          padding: const EdgeInsets.all(2),
          child: prism.PressSurface(
            fill: Colors.transparent,
            shape: const CircleBorder(),
            side: BorderSide(
              color: selected ? ringColor : foreground.withValues(alpha: 0.28),
              width: selected ? 2.0 : 0.75,
            ),
            selected: selected,
            padding: const EdgeInsets.all(3),
            clipsChild: true,
            onPressed: onTap,
            child: AnimatedScale(
              duration: motion,
              curve: Curves.fastOutSlowIn,
              scale: selected ? 0.94 : 1.0,
              child: AnimatedContainer(
                duration: motion,
                curve: Curves.fastOutSlowIn,
                decoration: BoxDecoration(shape: BoxShape.circle, color: fill),
                child: Center(child: icon),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
