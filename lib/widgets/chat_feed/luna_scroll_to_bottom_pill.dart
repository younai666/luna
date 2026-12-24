import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';

/// Shared dual-material floating pill used in both DM and group chats to jump
/// back to the latest message while browsing older history.
class LunaScrollToBottomPill extends StatelessWidget {
  const LunaScrollToBottomPill({
    super.key,
    required this.pillKey,
    required this.visible,
    required this.label,
    required this.emphasized,
    required this.onTap,
  });

  final Key pillKey;
  final bool visible;
  final String label;
  final bool emphasized;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final bool isStandard = LunaSurface.isStandardOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color accent = LunaThemeScope.of(context).accentColor;
    final Color ink = LunaBackdropStyle.glassForegroundOf(context);
    final Color color = emphasized
        ? (isStandard
              ? scheme.onPrimaryContainer
              : LunaColors.accentOnGlass(context, accent))
        : (isStandard ? scheme.onSurface : ink);

    final Widget pillContent = Row(
      mainAxisSize: MainAxisSize.min,
      spacing: 7,
      children: <Widget>[
        LunaGlyph.downArrow(size: 13, color: color),
        Text(
          label,
          style: TextStyle(
            color: color,
            fontSize: 13,
            fontWeight: FontWeight.w600,
          ),
        ),
      ],
    );

    return LunaGlassReveal(
      child: !visible
          ? null
          : (isStandard
                ? Semantics(
                    button: true,
                    label: label,
                    child: DecoratedBox(
                      decoration: ShapeDecoration(
                        shape: prism.AppShape.full,
                        shadows: LunaSurface.floatingShadowsOf(context),
                      ),
                      child: prism.PressSurface(
                        key: pillKey,
                        fill: emphasized
                            ? scheme.primaryContainer
                            : LunaSurface.floatingFillOf(context),
                        shape: prism.AppShape.full,
                        side: emphasized
                            ? BorderSide.none
                            : LunaSurface.floatingBorderSideOf(
                                context,
                                alwaysOnPureBlack: true,
                              ),
                        padding: const EdgeInsets.symmetric(
                          horizontal: 13,
                          vertical: 9,
                        ),
                        onPressed: () {
                          HapticFeedback.selectionClick();
                          onTap();
                        },
                        child: pillContent,
                      ),
                    ),
                  )
                : LiquidGlassCard(
                    key: pillKey,
                    semanticsLabel: label,
                    interactive: true,
                    onTap: () {
                      HapticFeedback.selectionClick();
                      onTap();
                    },
                    overlayStyle: LiquidGlassOverlayStyle.frosted,
                    borderRadius: 99,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 12,
                      vertical: 9,
                    ),
                    child: pillContent,
                  )),
    );
  }
}
