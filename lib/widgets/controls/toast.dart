part of '../luna_cute_controls.dart';

/// Placement anchor for [showLunaToast].
enum LunaToastAnchor {
  /// Automatically morphs the top [LunaGlassPageHeader] title in-place on
  /// fullscreen sub-pages; falls back to an elevated Liquid Glass pill above
  /// the composer or dock on screens without a page header.
  auto,

  /// Forces an elevated floating Liquid Glass pill above bottom controls.
  floating,
}

const double _toastHorizontalPadding = 16.0;
const TextStyle _toastTextStyle = TextStyle(
  inherit: false,
  color: Color(0xFFF1F1F5),
  fontSize: 14.0,
  fontWeight: FontWeight.w600,
  height: 1.18,
  decoration: TextDecoration.none,
);

class _LunaToastSurface extends StatelessWidget {
  const _LunaToastSurface({
    required this.shader,
    required this.emphasized,
    required this.child,
    this.repaint,
    this.ripple = 0.0,
  });

  final ui.FragmentShader? shader;
  final bool emphasized;
  final Widget child;
  final Listenable? repaint;
  final double ripple;

  static Color foregroundOf(
    BuildContext context, {
    required bool emphasized,
  }) {
    if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard) {
      final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
      return emphasized ? scheme.onErrorContainer : scheme.onSurface;
    }
    return LunaBackdropStyle.glassForegroundOf(context);
  }

  @override
  Widget build(BuildContext context) {
    if (LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard) {
      return DecoratedBox(
        decoration: ShapeDecoration(
          color: LunaSurface.floatingFillOf(context, emphasized: emphasized),
          shape: prism.AppShape.full.copyWith(
            side: LunaSurface.floatingBorderSideOf(
              context,
              emphasized: emphasized,
              alwaysOnPureBlack: true,
            ),
          ),
          shadows: LunaSurface.floatingShadowsOf(context),
        ),
        child: child,
      );
    }
    return ClipPath(
      clipper: const ShapeBorderClipper(shape: StadiumBorder()),
      child: LiquidGlassBackdrop(
        shader: shader,
        dpr: MediaQuery.devicePixelRatioOf(context),
        repaint: repaint,
        geometryBuilder: (Size size) => LiquidGlassGeometry(
          barRect: (Offset.zero & size).deflate(0.5),
          barRadius: size.height * 0.5,
          press: ripple * 0.10,
          ripple: ripple,
          rimIntensity: 0.59,
          frostStrength: 0.32,
          rimAngleRad: 0.20,
        ),
        child: ColoredBox(
          color: LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light
              ? (emphasized ? const Color(0x33F6D8CE) : const Color(0x26FFFFFF))
              : (emphasized
                    ? const Color(0x881D1716)
                    : const Color(0x88141416)),
          child: child,
        ),
      ),
    );
  }
}

/// Registry connecting [showLunaToast] / [dismissLunaToast] to the active
/// topmost [LunaGlassPageHeader] so sub-page titles morph in-place into a
/// refractive Liquid Glass feedback capsule with zero bottom clutter.
class _LunaHeaderToastRegistry {
  _LunaHeaderToastRegistry._();

  static final List<_LunaGlassPageHeaderState> _stack =
      <_LunaGlassPageHeaderState>[];

  static void register(_LunaGlassPageHeaderState state) {
    _stack.remove(state);
    _stack.add(state);
  }

  static void unregister(_LunaGlassPageHeaderState state) {
    _stack.remove(state);
  }

  static _LunaGlassPageHeaderState? findActiveTarget() {
    for (int i = _stack.length - 1; i >= 0; i--) {
      final _LunaGlassPageHeaderState candidate = _stack[i];
      if (!candidate.mounted) continue;
      final ModalRoute<dynamic>? route = ModalRoute.of(candidate.context);
      if (route == null || route.isCurrent) {
        return candidate;
      }
    }
    return null;
  }

  static void dismissAll() {
    for (final _LunaGlassPageHeaderState state in List.of(_stack)) {
      if (state.mounted) {
        state.dismissToast();
      }
    }
  }
}

/// Context-aware Liquid Glass feedback manager:
/// - On fullscreen sub-pages with [LunaGlassPageHeader], routes to the header's
///   in-place title-to-Liquid-Glass capsule morph (zero bottom button overlap).
/// - On canvas/tab views, floats cleanly above the bottom input bar or dock.
class _LunaToastManager {
  _LunaToastManager._();

  static OverlayEntry? _entry;
  static GlobalKey<_LunaLiquidToastBannerState>? _bannerKey;
  static ModalRoute<dynamic>? _ownerRoute;

  static void show(
    BuildContext context,
    String message, {
    bool isError = false,
    bool isDestructive = false,
    LunaToastAnchor anchor = LunaToastAnchor.auto,
  }) {
    if (anchor == LunaToastAnchor.auto) {
      final _LunaGlassPageHeaderState? header =
          _LunaHeaderToastRegistry.findActiveTarget();
      if (header != null) {
        _disposeEntry();
        header.showToast(message, isError: isError || isDestructive);
        return;
      }
    }

    final OverlayState? overlay = Overlay.maybeOf(context, rootOverlay: true);
    if (overlay == null) return;

    final Color? backdrop = LunaBackdropStyle.solidColorOf(context);
    final bool adaptive =
        LunaBackdropStyle.glassToneOf(context) != LunaGlassTone.darkOverLight;
    final LunaResolvedTheme resolved = LunaThemeScope.of(context);
    final ModalRoute<dynamic>? route = ModalRoute.of(context);

    final _LunaLiquidToastBannerState? active = _bannerKey?.currentState;
    if (_entry != null &&
        active != null &&
        active.mounted &&
        active.widget.anchor == anchor) {
      _ownerRoute = route;
      active.update(
        message: message,
        isError: isError,
        isDestructive: isDestructive,
      );
      return;
    }

    _disposeEntry();
    final GlobalKey<_LunaLiquidToastBannerState> key =
        GlobalKey<_LunaLiquidToastBannerState>();
    _bannerKey = key;
    _ownerRoute = route;
    late final OverlayEntry entry;
    entry = OverlayEntry(
      builder: (BuildContext ctx) => LunaThemeScope(
        resolved: resolved,
        child: prism.Theme(
          data: resolved.prismTheme,
          child: LunaBackdropStyle(
            solidColor: backdrop,
            adaptiveGlass: adaptive,
            child: _LunaLiquidToastBanner(
              key: key,
              initialMessage: message,
              initialIsError: isError,
              initialIsDestructive: isDestructive,
              anchor: anchor,
              onDismissed: () {
                if (_entry == entry) {
                  _disposeEntry();
                }
              },
            ),
          ),
        ),
      ),
    );
    _entry = entry;
    overlay.insert(entry);
  }

  static void dismiss() {
    final bool inBuildOrFinalize =
        SchedulerBinding.instance.schedulerPhase ==
        SchedulerPhase.persistentCallbacks;
    if (inBuildOrFinalize) {
      // Called from a departing page's dispose() during finalizeTree():
      // preserve any floating toast owned by the currently active route so
      // popping a sub-page does not kill or lock the parent's fresh toast.
      final OverlayEntry? staleEntry =
          (_ownerRoute != null && _ownerRoute!.isCurrent) ? null : _entry;
      SchedulerBinding.instance.addPostFrameCallback((_) {
        _LunaHeaderToastRegistry.dismissAll();
        if (staleEntry != null && identical(_entry, staleEntry)) {
          final _LunaLiquidToastBannerState? active = _bannerKey?.currentState;
          if (active != null && active.mounted) {
            active.dismissNow();
          } else {
            _disposeEntry();
          }
        }
      });
      return;
    }
    _LunaHeaderToastRegistry.dismissAll();
    final _LunaLiquidToastBannerState? active = _bannerKey?.currentState;
    if (active != null && active.mounted) {
      active.dismissNow();
    } else {
      _disposeEntry();
    }
  }

  static void _disposeEntry() {
    _entry?.remove();
    _entry?.dispose();
    _entry = null;
    _bannerKey = null;
    _ownerRoute = null;
  }
}

class _LunaLiquidToastBanner extends StatefulWidget {
  const _LunaLiquidToastBanner({
    super.key,
    required this.initialMessage,
    required this.initialIsError,
    required this.initialIsDestructive,
    required this.anchor,
    required this.onDismissed,
  });

  final String initialMessage;
  final bool initialIsError;
  final bool initialIsDestructive;
  final LunaToastAnchor anchor;
  final VoidCallback onDismissed;

  @override
  State<_LunaLiquidToastBanner> createState() => _LunaLiquidToastBannerState();
}

class _LunaLiquidToastBannerState extends State<_LunaLiquidToastBanner>
    with
        SingleTickerProviderStateMixin,
        LiquidGlassShaderState<_LunaLiquidToastBanner> {
  static const _easeOut = Cubic(0.23, 1.0, 0.32, 1.0);

  late final AnimationController _progress;
  Timer? _hideTimer;
  late String _message;
  late bool _emphasized;
  bool _isDismissing = false;

  @override
  void initState() {
    super.initState();
    _message = widget.initialMessage;
    _emphasized = widget.initialIsError || widget.initialIsDestructive;
    _progress = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 220),
      reverseDuration: const Duration(milliseconds: 160),
    );
    LunaGlassMotion.settle(_progress, 1.0);
    _scheduleHide();
  }

  void update({
    required String message,
    required bool isError,
    required bool isDestructive,
  }) {
    setState(() {
      _message = message;
      _emphasized = isError || isDestructive;
      _isDismissing = false;
    });
    if (_progress.value < 1.0) LunaGlassMotion.settle(_progress, 1.0);
    _scheduleHide();
  }

  void _scheduleHide() {
    _hideTimer?.cancel();
    _hideTimer = Timer(
      Duration(milliseconds: _emphasized ? 2600 : 2100),
      dismissNow,
    );
  }

  void dismissNow() {
    if (_isDismissing || !mounted) return;
    _isDismissing = true;
    _hideTimer?.cancel();
    if (SchedulerBinding.instance.schedulerPhase !=
        SchedulerPhase.persistentCallbacks) {
      setState(() {});
    } else {
      SchedulerBinding.instance.addPostFrameCallback((_) {
        if (mounted) setState(() {});
      });
    }
    LunaGlassMotion.settle(
      _progress,
      0.0,
      reverse: true,
      disableAnimations: MediaQuery.disableAnimationsOf(context),
    ).whenCompleteOrCancel(() {
      if (mounted && _isDismissing) widget.onDismissed();
    });
  }

  @override
  void dispose() {
    _hideTimer?.cancel();
    _progress.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final double safeBottom = MediaQuery.paddingOf(context).bottom;
    final double keyboard = MediaQuery.viewInsetsOf(context).bottom;
    final bool reduceMotion = MediaQuery.disableAnimationsOf(context);
    final Color foreground = _LunaToastSurface.foregroundOf(
      context,
      emphasized: _emphasized,
    );
    final double bottom = math.max(keyboard, safeBottom) + 92.0;

    return Positioned(
      left: 24.0,
      right: 24.0,
      bottom: bottom,
      child: IgnorePointer(
        ignoring: _isDismissing,
        child: Center(
          child: AnimatedBuilder(
            animation: _progress,
            builder: (context, child) {
              final double v = _progress.value.clamp(0.0, 1.0);
              final remaining = 1.0 - v;
              return Opacity(
                opacity: v,
                child: Transform.translate(
                  offset: Offset(0.0, reduceMotion ? 0.0 : 8.0 * remaining),
                  child: Transform.scale(
                    scale: reduceMotion ? 1.0 : 1.0 - 0.04 * remaining,
                    child: child,
                  ),
                ),
              );
            },
            child: GestureDetector(
              onTap: dismissNow,
              onVerticalDragEnd: (details) {
                if ((details.primaryVelocity ?? 0.0) > 120.0) dismissNow();
              },
              child: _LunaToastSurface(
                shader: glassShader,
                emphasized: _emphasized,
                repaint: _progress,
                child: AnimatedSize(
                  alignment: Alignment.center,
                  duration: reduceMotion
                      ? Duration.zero
                      : const Duration(milliseconds: 170),
                  curve: _easeOut,
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(minHeight: 40.0),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: _toastHorizontalPadding,
                        vertical: 10.0,
                      ),
                      child: Center(
                        widthFactor: 1,
                        heightFactor: 1,
                        child: Semantics(
                          liveRegion: true,
                          label: _message,
                          excludeSemantics: true,
                          child: AnimatedSwitcher(
                            duration: const Duration(milliseconds: 140),
                            switchInCurve: Curves.easeOutCubic,
                            child: Text(
                              _message,
                              key: ValueKey(_message),
                              maxLines: 2,
                              overflow: TextOverflow.ellipsis,
                              textAlign: TextAlign.center,
                              style: _toastTextStyle.copyWith(
                                color: foreground,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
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

/// Shows context-aware Liquid Glass feedback:
/// - Fullscreen sub-pages: morphs the centered header title in-place into a
///   refractive Liquid Glass capsule.
/// - Sidebar disappearance actions (`anchor: LunaToastAnchor.sidebar`): floats
///   inside the sidebar's blank canvas well above `聊天` + settings gear.
void showLunaToast(
  BuildContext context,
  String message, {
  bool isError = false,
  bool isDestructive = false,
  LunaToastAnchor anchor = LunaToastAnchor.auto,
}) {
  final label = message.trim();
  if (label.isEmpty) return;
  HapticFeedback.selectionClick();
  _LunaToastManager.show(
    context,
    label,
    isError: isError,
    isDestructive: isDestructive,
    anchor: anchor,
  );
}

/// Dismisses any active header title capsule or floating liquid toast smoothly.
void dismissLunaToast() => _LunaToastManager.dismiss();
