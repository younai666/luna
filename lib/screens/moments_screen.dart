import 'package:flutter/material.dart';

import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_floating_navigation_dock.dart';

/// Reserved Tab 2 (`朋友圈`) shell matching Luna's adaptive backdrop,
/// ready to host character moments and dynamic feeds in future releases.
class MomentsScreen extends StatelessWidget {
  const MomentsScreen({super.key});

  static const Key screenKey = Key('luna_moments_screen');

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safe = MediaQuery.paddingOf(context);
    final double bottomClearance = LunaFloatingNavigationDock.insetOf(context);

    return Scaffold(
      key: screenKey,
      backgroundColor: Colors.transparent,
      body: LunaPageBackdrop(
        isChat: false,
        adaptiveGlass: true,
        child: Builder(
          builder: (context) {
            final Color pageInk = LunaBackdropStyle.pageForegroundOf(context);
            return Stack(
              fit: StackFit.expand,
              children: <Widget>[
                Padding(
                  padding: EdgeInsets.fromLTRB(
                    24.0 + safe.left,
                    safe.top + 82.0,
                    24.0 + safe.right,
                    bottomClearance,
                  ),
                  child: Center(
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        Text(
                          '敬请期待',
                          style: TextStyle(
                            color: pageInk.withValues(alpha: 0.76),
                            fontSize: 17.5,
                            fontWeight: FontWeight.w600,
                            letterSpacing: 0.6,
                          ),
                        ),
                        const SizedBox(height: 8.0),
                        Text(
                          '角色的日常瞬间与动态即将到来',
                          textAlign: TextAlign.center,
                          style: TextStyle(
                            color: pageInk.withValues(alpha: 0.48),
                            fontSize: 13.5,
                            height: 1.5,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
                Positioned(
                  left: 20.0 + safe.left,
                  right: 20.0 + safe.right,
                  top: safe.top + 10.0,
                  height: 46.0,
                  child: Align(
                    alignment: Alignment.centerLeft,
                    child: Semantics(
                      header: true,
                      child: Text(
                        '朋友圈',
                        style: TextStyle(
                          color: pageInk,
                          fontSize: 22.0,
                          fontWeight: FontWeight.w700,
                          height: 1.0,
                          letterSpacing: 0.3,
                        ),
                      ),
                    ),
                  ),
                ),
              ],
            );
          },
        ),
      ),
    );
  }
}
