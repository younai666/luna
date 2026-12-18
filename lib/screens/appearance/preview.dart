part of '../appearance_screen.dart';

class _ThemeLivePreview extends StatelessWidget {
  const _ThemeLivePreview({
    required this.config,
    required this.resolved,
    required this.chatResolved,
    required this.showHomeBackground,
  });

  final AppearanceConfigDto config;
  final LunaResolvedTheme resolved;
  final LunaResolvedTheme chatResolved;
  final bool showHomeBackground;

  @override
  Widget build(BuildContext context) {
    final Duration motion = context.motionDuration(prism.midDuration);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final bool isLiquid = resolved.isLiquidGlass;

    return LunaSurface(
      borderRadius: 26,
      rimAngleRad: 0.26,
      padding: const EdgeInsets.all(10),
      child: prism.FadeThroughBox(
        alignment: Alignment.center,
        child: showHomeBackground
            ? SizedBox(
                key: const Key('luna_appearance_home_preview'),
                height: 124,
                child: Center(
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          LunaGlyph.appearance(
                            color: LunaBackdropStyle.glassForegroundOf(context),
                            size: 20,
                          ),
                          const SizedBox(width: 8),
                          Text(
                            '主页背景预览',
                            style: TextStyle(
                              fontSize: 15,
                              fontWeight: FontWeight.w600,
                              color: LunaBackdropStyle.glassForegroundOf(
                                context,
                              ),
                            ),
                          ),
                        ],
                      ),
                      const SizedBox(height: 10),
                      AnimatedContainer(
                        duration: motion,
                        curve: Curves.fastOutSlowIn,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 14,
                          vertical: 6,
                        ),
                        decoration: ShapeDecoration(
                          color: prism.SurfaceLevel.block.colorOf(scheme),
                          shape: prism.AppShape.full,
                        ),
                        child: prism.FadeBox(
                          child: Text(
                            '${resolved.monetSourceLabel} · ${lunaColorStyleLabel(resolved.colorStyle)}',
                            key: ValueKey<String>(
                              '${resolved.monetSourceLabel}_${resolved.colorStyle.name}',
                            ),
                            style: TextStyle(
                              fontSize: 12,
                              color: scheme.onSurfaceVariant,
                              fontWeight: FontWeight.w500,
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              )
            : ClipPath(
                key: const Key('luna_appearance_chat_preview_clip'),
                clipper: ShapeBorderClipper(shape: prism.AppShape.all(18)),
                child: LunaWallpaperAvailability.backdrop(
                  path: config.chatBgImagePath,
                  sampleOver: chatResolved.chatBackgroundColor,
                  builder: (context, existingPath, light) {
                    final Color chatColor = chatResolved.chatBackgroundColor;
                    final Brightness chatCanvasBrightness = existingPath != null
                        ? chatResolved.brightness
                        : (LunaColors.isLight(chatColor)
                              ? Brightness.light
                              : Brightness.dark);
                    final LunaResolvedTheme effectiveChat =
                        chatCanvasBrightness == chatResolved.brightness
                        ? chatResolved
                        : LunaThemeResolver.resolve(
                            config,
                            platformBrightness:
                                MediaQuery.platformBrightnessOf(context),
                            systemAccent: LunaMonetService.systemAccent.value,
                            preferChatWallpaper: true,
                            brightnessOverride: chatCanvasBrightness,
                          );
                    final prism.ColorScheme chatScheme =
                        effectiveChat.prismScheme;
                    final Color userFill = effectiveChat.userBubbleColor;
                    final Color aiFill = effectiveChat.aiBubbleColor;
                    final Color accent = effectiveChat.accentColor;
                    final Color inputFill = isLiquid
                        ? ((light?.light ?? LunaColors.isLight(chatColor))
                              ? const Color(0x99FFFFFF)
                              : const Color(0x5218181D))
                        : prism.SurfaceLevel.floatingOf(
                            chatScheme,
                          ).colorOf(chatScheme).withValues(
                            alpha: existingPath != null ? 0.88 : 1.0,
                          );
                    final Color inputText = existingPath != null && isLiquid
                        ? (light?.light == true
                                  ? LunaColors.ivoryForeground
                                  : LunaColors.pureWhite)
                              .withValues(alpha: 0.72)
                        : chatScheme.onSurfaceVariant;
                    final String placeholder = '发一条消息…';

                    return AnimatedContainer(
                      key: const Key('luna_appearance_chat_preview'),
                      duration: motion,
                      curve: Curves.fastOutSlowIn,
                      color: chatColor,
                      child: ConstrainedBox(
                        constraints: const BoxConstraints(minHeight: 112),
                        child: Stack(
                          fit: StackFit.passthrough,
                          children: <Widget>[
                            Positioned.fill(
                              child: prism.FadeBox(
                                child: existingPath != null
                                    ? Stack(
                                        key: ValueKey<String>(existingPath),
                                        fit: StackFit.expand,
                                        children: <Widget>[
                                          LunaCoverFileImage(
                                            path: existingPath,
                                          ),
                                          DecoratedBox(
                                            decoration: BoxDecoration(
                                              gradient: light!.scrim,
                                            ),
                                          ),
                                        ],
                                      )
                                    : const SizedBox.shrink(
                                        key: ValueKey<String>('no_preview_bg'),
                                      ),
                              ),
                            ),
                            Padding(
                              padding: const EdgeInsets.fromLTRB(
                                12,
                                12,
                                12,
                                10,
                              ),
                              child: Column(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  Align(
                                    alignment: Alignment.centerRight,
                                    child: _bubble(
                                      '晚风好温柔',
                                      userFill,
                                      isUser: true,
                                      duration: motion,
                                    ),
                                  ),
                                  const SizedBox(height: 8),
                                  Align(
                                    alignment: Alignment.centerLeft,
                                    child: _bubble(
                                      '一起出去走走？',
                                      aiFill,
                                      isUser: false,
                                      duration: motion,
                                    ),
                                  ),
                                  const SizedBox(height: 10),
                                  Row(
                                    children: <Widget>[
                                      Expanded(
                                        child: AnimatedContainer(
                                          duration: motion,
                                          curve: Curves.fastOutSlowIn,
                                          height: 40,
                                          padding: const EdgeInsets.symmetric(
                                            horizontal: 14,
                                          ),
                                          alignment: Alignment.centerLeft,
                                          decoration: ShapeDecoration(
                                            color: inputFill,
                                            shape: StadiumBorder(
                                              side: BorderSide(
                                                color: chatScheme.outlineVariant
                                                    .withValues(alpha: 0.35),
                                                width: 0.7,
                                              ),
                                            ),
                                          ),
                                          child: prism.FadeBox(
                                            alignment: Alignment.centerLeft,
                                            child: AnimatedDefaultTextStyle(
                                              key: ValueKey<String>(
                                                placeholder,
                                              ),
                                              duration: motion,
                                              curve: Curves.fastOutSlowIn,
                                              style: TextStyle(
                                                color: inputText,
                                                fontSize: 13,
                                              ),
                                              child: Text(
                                                placeholder,
                                                maxLines: 1,
                                                overflow: TextOverflow.ellipsis,
                                              ),
                                            ),
                                          ),
                                        ),
                                      ),
                                      const SizedBox(width: 8),
                                      LunaBackdropStyle(
                                        lightWallpaper: light?.light ?? false,
                                        solidColor: existingPath == null
                                            ? chatColor
                                            : null,
                                        child: LunaSendButtonFace(
                                          accent: accent,
                                        ),
                                      ),
                                    ],
                                  ),
                                ],
                              ),
                            ),
                          ],
                        ),
                      ),
                    );
                  },
                ),
              ),
      ),
    );
  }

  Widget _bubble(
    String text,
    Color fill, {
    required bool isUser,
    required Duration duration,
  }) => AnimatedContainer(
    key: Key(
      isUser ? 'luna_appearance_user_preview' : 'luna_appearance_ai_preview',
    ),
    duration: duration,
    curve: Curves.fastOutSlowIn,
    padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 7),
    decoration: BoxDecoration(
      color: fill,
      borderRadius: BorderRadius.circular(16),
      border: Border.all(
        color: LunaColors.bubbleBorder(fill, isUser: isUser),
        width: 0.6,
      ),
    ),
    child: AnimatedDefaultTextStyle(
      duration: duration,
      curve: Curves.fastOutSlowIn,
      style: TextStyle(color: LunaColors.onFill(fill), fontSize: 13.5),
      child: Text(text, maxLines: 1, overflow: TextOverflow.ellipsis),
    ),
  );
}
