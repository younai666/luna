import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/screens/luna_sticker_library_screen.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_sticker_library.dart';
import 'package:luna/src/rust/api/stickers.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_cute_controls.dart' show showLunaToast;
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_sticker_grid.dart';
import 'package:luna/widgets/luna_send_motion.dart';
import 'package:luna/widgets/luna_surface.dart';

enum LunaComposerDrawer {
  closed,
  keyboard,
  more,
  stickers;

  bool get isPanel => this == more || this == stickers;
}

double lunaComposerBottomSpacing(double safe, double keyboard, double panel) =>
    math.max(safe + 20, math.max(keyboard, panel) + 12);

/// The keyboard and full-width drawer follow the same geometry in both chats.
mixin LunaComposerLayout<T extends StatefulWidget> on State<T>, TickerProvider {
  final sendMotion = LunaSendMotion();
  final FocusNode composerFocus = FocusNode();
  final ValueNotifier<double> inputBarVisibleHeight = ValueNotifier<double>(
    56.0,
  );

  LunaComposerDrawer composerDrawer = LunaComposerDrawer.closed;
  LunaComposerDrawer visiblePanel = LunaComposerDrawer.more;
  late final LunaSpringValue drawerHeight = LunaSpringValue(this, 0, rest: .2);
  double panelLayoutHeight = 280;
  double _keyboardInset = 0;
  double _keyboardHeight = 0;
  Orientation? _orientation;
  Timer? _keyboardHandoff;

  @override
  void initState() {
    super.initState();
    composerFocus.addListener(_handleComposerFocus);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _updateKeyboardInset();
  }

  @override
  void dispose() {
    composerFocus.removeListener(_handleComposerFocus);
    composerFocus.dispose();
    _keyboardHandoff?.cancel();
    drawerHeight.dispose();
    inputBarVisibleHeight.dispose();
    super.dispose();
  }

  void updateInputBarHeight(double height) {
    if ((inputBarVisibleHeight.value - height).abs() > 0.5) {
      inputBarVisibleHeight.value = height;
    }
  }

  void _updateKeyboardInset() {
    final orientation = MediaQuery.orientationOf(context);
    if (_orientation != orientation) {
      _orientation = orientation;
      _keyboardHeight = 0;
    }
    final previous = _keyboardInset;
    final inset = MediaQuery.viewInsetsOf(context).bottom;
    final navigationInset = MediaQuery.viewPaddingOf(context).bottom;
    // Android can report only the navigation area during an IME transition.
    _keyboardInset = inset > navigationInset + .5 ? inset : 0;
    if (_keyboardInset > .5) {
      if (composerDrawer == LunaComposerDrawer.keyboard) {
        _keyboardHeight = previous <= .5
            ? _keyboardInset
            : math.max(_keyboardHeight, _keyboardInset);
      }
      if (_keyboardHandoff != null && previous != _keyboardInset) {
        if (_keyboardInset >= drawerHeight.value - .5) {
          _retractDrawer();
        } else {
          // A shorter IME can settle below the sheet. Wait only while moving.
          _keyboardHandoff!.cancel();
          _keyboardHandoff = Timer(
            const Duration(milliseconds: 80),
            _retractDrawer,
          );
        }
      }
    } else {
      if (previous > .5 && composerDrawer == LunaComposerDrawer.keyboard) {
        composerDrawer = LunaComposerDrawer.closed;
        _retractDrawer();
        composerFocus.unfocus();
      }
    }
  }

  void _retractDrawer() {
    _keyboardHandoff?.cancel();
    _keyboardHandoff = null;
    drawerHeight.springTo(
      0,
      LunaGlassMotion.panel,
      snap: MediaQuery.disableAnimationsOf(context),
    );
  }

  void _setDrawer(LunaComposerDrawer next) {
    if (next == composerDrawer) return;
    _keyboardHandoff?.cancel();
    _keyboardHandoff = null;
    final switchingPanels = composerDrawer.isPanel && next.isPanel;
    setState(() {
      composerDrawer = next;
      if (next.isPanel) {
        visiblePanel = next;
        if (!switchingPanels) {
          // Include the system navigation inset in both the keyboard and sheet.
          final fallback = math.min(
            280.0,
            MediaQuery.sizeOf(context).height * .47,
          );
          // An IME that was interrupted while opening may be shorter than a row.
          final minimum = MediaQuery.viewPaddingOf(context).bottom + 112;
          final measured = _keyboardInset >= minimum
              ? _keyboardInset
              : _keyboardHeight;
          panelLayoutHeight = measured >= minimum ? measured : fallback;
        }
      }
    });
    if (next.isPanel) {
      // Keep the same occupied area as Android moves its keyboard offscreen.
      if (_keyboardInset > drawerHeight.value) {
        drawerHeight.jumpTo(math.min(_keyboardInset, panelLayoutHeight));
      }
      drawerHeight.springTo(
        panelLayoutHeight,
        LunaGlassMotion.panel,
        snap: MediaQuery.disableAnimationsOf(context),
      );
      composerFocus.unfocus();
    } else if (next == LunaComposerDrawer.keyboard &&
        drawerHeight.value > _keyboardInset + .5) {
      // A physical keyboard may never report an inset. Release in that case too.
      _keyboardHandoff = Timer(
        const Duration(milliseconds: 360),
        _retractDrawer,
      );
    } else {
      _retractDrawer();
    }
  }

  void _handleComposerFocus() {
    if (composerFocus.hasFocus) {
      _setDrawer(LunaComposerDrawer.keyboard);
    } else if (composerDrawer == LunaComposerDrawer.keyboard) {
      _setDrawer(LunaComposerDrawer.closed);
    }
  }

  void focusComposer() {
    _setDrawer(LunaComposerDrawer.keyboard);
    composerFocus.requestFocus();
  }

  void closeComposer() {
    _setDrawer(LunaComposerDrawer.closed);
    composerFocus.unfocus();
  }

  void toggleMore() {
    HapticFeedback.selectionClick();
    _setDrawer(
      composerDrawer == LunaComposerDrawer.more
          ? LunaComposerDrawer.closed
          : LunaComposerDrawer.more,
    );
  }

  void toggleStickers() {
    HapticFeedback.selectionClick();
    if (composerDrawer == LunaComposerDrawer.stickers) {
      focusComposer();
    } else {
      _setDrawer(LunaComposerDrawer.stickers);
      unawaited(_loadStickers());
    }
  }

  Future<void> _loadStickers() async {
    try {
      await LunaStickerLibrary.user.load();
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      if (mounted) showLunaToast(context, '无法读取表情包', isError: true);
    }
  }

  void openStickerLibrary() {
    Navigator.of(context).push<void>(
      LunaGlassPageRoute<void>(
        builder: (_) => const LunaStickerLibraryScreen(),
      ),
    );
  }
}

class LunaKeyboardAwareInputBarSlot extends StatelessWidget {
  const LunaKeyboardAwareInputBarSlot({
    super.key,
    required this.child,
    required this.drawerHeight,
    required this.panelLayoutHeight,
    required this.panel,
  });

  final Widget child;
  final LunaSpringValue drawerHeight;
  final double panelLayoutHeight;
  final Widget panel;

  @override
  Widget build(BuildContext context) {
    final double safeBottom = MediaQuery.viewPaddingOf(context).bottom;
    final double keyboardInset = MediaQuery.viewInsetsOf(context).bottom;
    return AnimatedBuilder(
      animation: drawerHeight,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 16),
        child: Align(
          alignment: Alignment.center,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 560),
            child: child,
          ),
        ),
      ),
      builder: (context, composer) {
        final height = math.max(0.0, drawerHeight.value);
        return Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            composer!,
            SizedBox(
              width: double.infinity,
              height: lunaComposerBottomSpacing(
                safeBottom,
                keyboardInset,
                height,
              ),
              child: height <= .2
                  ? null
                  : Align(
                      alignment: Alignment.bottomCenter,
                      child: SizedBox(
                        width: double.infinity,
                        height: height,
                        child: ClipRect(
                          child: OverflowBox(
                            alignment: Alignment.topCenter,
                            minHeight: panelLayoutHeight,
                            maxHeight: panelLayoutHeight,
                            child: panel,
                          ),
                        ),
                      ),
                    ),
            ),
          ],
        );
      },
    );
  }
}

class LunaComposerPanel extends StatefulWidget {
  const LunaComposerPanel({
    super.key,
    required this.drawer,
    required this.onAlbum,
    required this.onCamera,
    this.onCall,
    required this.onManageStickers,
    required this.onSticker,
    this.sendMotion,
  });

  static const panelKey = Key('luna_composer_panel');
  static const cameraKey = Key('luna_camera_action');

  final LunaComposerDrawer drawer;
  final VoidCallback onAlbum;
  final VoidCallback onCamera;
  final VoidCallback? onCall;
  final VoidCallback onManageStickers;
  final ValueChanged<StickerDto> onSticker;
  final LunaSendMotion? sendMotion;

  @override
  State<LunaComposerPanel> createState() => _LunaComposerPanelState();
}

class _LunaComposerPanelState extends State<LunaComposerPanel>
    with LiquidGlassShaderState<LunaComposerPanel> {
  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final Widget switcher = Padding(
      padding: EdgeInsets.only(
        bottom: MediaQuery.viewPaddingOf(context).bottom,
      ),
      child: AnimatedSwitcher(
        duration: MediaQuery.disableAnimationsOf(context)
            ? Duration.zero
            : const Duration(milliseconds: 190),
        switchInCurve: Curves.easeOutCubic,
        switchOutCurve: Curves.easeOutCubic,
        layoutBuilder: (current, outgoing) => Stack(
          fit: StackFit.expand,
          children: [
            for (final previous in outgoing)
              IgnorePointer(child: ExcludeSemantics(child: previous)),
            ?current,
          ],
        ),
        transitionBuilder: (child, motion) => FadeTransition(
          opacity: motion,
          child: SlideTransition(
            position: Tween(
              begin: const Offset(0, .055),
              end: Offset.zero,
            ).animate(motion),
            child: child,
          ),
        ),
        child: widget.drawer == LunaComposerDrawer.more
            ? _buildMore(ink)
            : ListenableBuilder(
                key: const ValueKey('stickers'),
                listenable: LunaStickerLibrary.user.changes,
                builder: (_, _) => Listener(
                  onPointerDown: (event) =>
                      widget.sendMotion?.stickerTap = event.position,
                  child: LunaStickerGrid(
                    key: const PageStorageKey('luna_chat_sticker_grid'),
                    items: LunaStickerLibrary.user.items,
                    onAdd: widget.onManageStickers,
                    onTap: widget.onSticker,
                    showContextMenu: true,
                  ),
                ),
              ),
      ),
    );

    if (isStandard) {
      final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
      final bool dark = scheme.brightness == Brightness.dark;
      final ShapeBorder shape = RoundedSuperellipseBorder(
        borderRadius: const BorderRadius.vertical(top: Radius.circular(26)),
        side: BorderSide(
          color: scheme.outlineVariant.withValues(alpha: dark ? 0.36 : 0.26),
          width: 0.65,
        ),
      );
      return ClipPath(
        key: LunaComposerPanel.panelKey,
        clipper: ShapeBorderClipper(shape: shape),
        child: DecoratedBox(
          decoration: ShapeDecoration(
            color: LunaSurface.tonalFillOf(
              context,
              level: prism.SurfaceLevel.floatingOf(scheme),
            ),
            shape: shape,
          ),
          child: prism.SurfaceScope(
            level: prism.SurfaceLevel.card,
            child: switcher,
          ),
        ),
      );
    }

    final surface =
        LunaBackdropStyle.solidColorOf(context) ??
        Theme.of(context).colorScheme.surface;
    final sheet = Color.alphaBlend(ink.withValues(alpha: .055), surface);
    const radius = Radius.circular(25);
    return ClipRRect(
      key: LunaComposerPanel.panelKey,
      borderRadius: const BorderRadius.vertical(top: radius),
      child: LiquidGlassBackdrop(
        shader: glassShader,
        dpr: MediaQuery.devicePixelRatioOf(context),
        geometryBuilder: (size) => LiquidGlassGeometry(
          barRect: Rect.fromLTWH(0, 0, size.width, size.height + radius.y),
          barRadius: radius.y,
          rimIntensity: .61,
          frostStrength: .54,
        ),
        child: ColoredBox(color: sheet.withValues(alpha: .89), child: switcher),
      ),
    );
  }

  Widget _buildMore(Color ink) => SingleChildScrollView(
    key: const ValueKey('more'),
    padding: const EdgeInsets.fromLTRB(16, 20, 16, 12),
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Expanded(
          child: _MoreAction(
            key: LiquidGlassInputBar.photoActionKey,
            title: '相册',
            ink: ink,
            icon: LunaGlyph.album(color: ink),
            onTap: widget.onAlbum,
          ),
        ),
        Expanded(
          child: _MoreAction(
            key: LunaComposerPanel.cameraKey,
            title: '拍照',
            ink: ink,
            icon: LunaGlyph.camera(size: 28, color: ink),
            onTap: widget.onCamera,
          ),
        ),
        if (widget.onCall != null)
          Expanded(
            child: _MoreAction(
              onTap: widget.onCall,
              title: '语音通话',
              ink: ink,
              icon: LunaGlyph.handset(size: 27, color: ink),
            ),
          ),
        if (widget.onCall == null) const Spacer(),
        const Spacer(),
      ],
    ),
  );
}

class _MoreAction extends StatelessWidget {
  const _MoreAction({
    super.key,
    required this.title,
    required this.ink,
    required this.icon,
    this.onTap,
  });

  final String title;
  final Color ink;
  final Widget icon;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    if (isStandard) {
      final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
      final bool dark = scheme.brightness == Brightness.dark;
      final Color tileFill = dark
          ? scheme.surfaceContainerHighest
          : scheme.surfaceContainerHigh;
      final Color labelColor = onTap == null
          ? scheme.onSurfaceVariant.withValues(alpha: 0.62)
          : scheme.onSurface;
      return Semantics(
        button: true,
        label: title,
        enabled: onTap != null,
        excludeSemantics: true,
        onTap: onTap,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          spacing: 8,
          children: [
            prism.PressSurface(
              fill: tileFill,
              shape: prism.AppShape.all(20),
              side: BorderSide(
                color: scheme.outlineVariant.withValues(
                  alpha: dark ? 0.34 : 0.24,
                ),
                width: 0.6,
              ),
              inert: onTap == null,
              onPressed: onTap == null
                  ? null
                  : () {
                      HapticFeedback.selectionClick();
                      onTap!();
                    },
              child: SizedBox.square(
                dimension: 62,
                child: Center(
                  child: Opacity(
                    opacity: onTap == null ? 0.56 : 1.0,
                    child: icon,
                  ),
                ),
              ),
            ),
            Text(
              title,
              textAlign: TextAlign.center,
              style: TextStyle(
                color: labelColor,
                fontSize: 13,
                fontWeight: FontWeight.w600,
              ),
            ),
          ],
        ),
      );
    }
    return Semantics(
      button: true,
      label: title,
      enabled: onTap != null,
      excludeSemantics: true,
      onTap: onTap,
      child: LunaElasticPress(
        pressedScale: .93,
        enabled: onTap != null,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: onTap == null
              ? null
              : () {
                  HapticFeedback.selectionClick();
                  onTap!();
                },
          child: Column(
            mainAxisSize: MainAxisSize.min,
            spacing: 8,
            children: [
              DecoratedBox(
                decoration: BoxDecoration(
                  color: ink.withValues(alpha: .075),
                  border: Border.all(
                    color: ink.withValues(alpha: .14),
                    width: .8,
                  ),
                  borderRadius: BorderRadius.circular(20),
                ),
                child: SizedBox.square(
                  dimension: 62,
                  child: Center(child: icon),
                ),
              ),
              Text(
                title,
                textAlign: TextAlign.center,
                style: TextStyle(
                  color: ink,
                  fontSize: 13,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
