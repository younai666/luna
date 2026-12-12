import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_group_mention_controller.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';

class LunaGroupMentionPicker extends StatefulWidget {
  const LunaGroupMentionPicker({
    super.key,
    required this.members,
    required this.maxHeight,
    required this.onPick,
    required this.onHeightChanged,
  });

  /// Null closes the list. An empty list still offers everyone.
  final List<GroupMemberDto>? members;
  final double maxHeight;
  final ValueChanged<GroupMemberDto?> onPick;
  final ValueChanged<double> onHeightChanged;

  static const panelKey = Key('luna_group_mention_picker');
  static const everyoneKey = Key('luna_group_mention_everyone');
  static Key memberKey(String id) => ValueKey('luna_group_mention_$id');

  @override
  State<LunaGroupMentionPicker> createState() => _LunaGroupMentionPickerState();
}

class _LunaGroupMentionPickerState extends State<LunaGroupMentionPicker>
    with SingleTickerProviderStateMixin {
  static const _rowHeight = 46.0;
  static const _gap = 8.0;
  late final _height = LunaSpringValue(this, 0, rest: .2)
    ..addListener(_motionChanged);
  List<GroupMemberDto> _retained = const [];
  bool _fast = false;
  bool _heightReportScheduled = false;
  double _reportedHeight = 0;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _retarget();
  }

  @override
  void didUpdateWidget(covariant LunaGroupMentionPicker oldWidget) {
    super.didUpdateWidget(oldWidget);
    _retarget();
  }

  void _retarget() {
    final options = widget.members;
    if (options != null) _retained = options;
    final target = options == null || widget.maxHeight < _rowHeight + _gap
        ? 0.0
        : math.min(widget.maxHeight, (options.length + 1) * _rowHeight + _gap);
    if (_height.target == target) return;
    _height.springTo(
      target,
      LunaGlassMotion.panel,
      snap: MediaQuery.disableAnimationsOf(context),
    );
  }

  double get _layoutHeight => _height.value.clamp(0, widget.maxHeight);

  void _motionChanged() {
    final moving = _height.isAnimating;
    final bool isLiquid =
        mounted &&
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.liquidGlass;
    if (isLiquid) {
      if (moving != _fast) {
        _fast = moving;
        if (moving) {
          LiquidGlassFastMotion.enter();
        } else {
          LiquidGlassFastMotion.exit();
        }
      }
      LiquidGlassFastMotion.notifyLayoutShift();
    } else if (_fast) {
      _fast = false;
      LiquidGlassFastMotion.exit();
    }
    _reportHeight();
  }

  void _reportHeight() {
    if (_heightReportScheduled ||
        (_layoutHeight - _reportedHeight).abs() < .25) {
      return;
    }
    _heightReportScheduled = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      _heightReportScheduled = false;
      _reportedHeight = _layoutHeight;
      widget.onHeightChanged(_reportedHeight);
    });
  }

  @override
  void dispose() {
    if (_fast) LiquidGlassFastMotion.exit();
    _height.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final accent = isStandard
        ? LunaThemeScope.of(context).accentColor
        : LunaColors.accentOnGlass(
            context,
            LunaThemeScope.of(context).accentColor,
          );
    final closing = widget.members == null;
    return AnimatedBuilder(
      animation: _height,
      builder: (context, child) {
        _reportHeight();
        final height = _layoutHeight;
        if (height <= _gap) return SizedBox(height: height);
        return SizedBox(
          height: height,
          child: Opacity(
            opacity: (height / (_rowHeight + _gap)).clamp(0, 1),
            child: child,
          ),
        );
      },
      child: IgnorePointer(
        ignoring: closing,
        child: ExcludeSemantics(
          excluding: closing,
          child: ExcludeFocus(
            excluding: closing,
            child: Padding(
              padding: const EdgeInsets.only(bottom: _gap),
              child: TextFieldTapRegion(
                child: LunaSurface(
                  key: LunaGroupMentionPicker.panelKey,
                  level: prism.SurfaceLevel.floatingOf(scheme),
                  borderRadius: 23,
                  borderSide: LunaSurface.floatingBorderSideOf(
                    context,
                    alwaysOnPureBlack: true,
                  ),
                  shadows: LunaSurface.floatingShadowsOf(
                    context,
                    prominent: true,
                  ),
                  overlayStyle: LiquidGlassOverlayStyle.frosted,
                  frostStrength: .62,
                  child: LayoutBuilder(
                    builder: (context, limits) {
                      final height = math.min(_rowHeight, limits.maxHeight);
                      return Column(
                        children: [
                          SizedBox(
                            height: height,
                            child: _row(null, ink, accent, isStandard),
                          ),
                          Expanded(
                            child: ListView.builder(
                              primary: false,
                              padding: EdgeInsets.zero,
                              physics: const BouncingScrollPhysics(),
                              itemExtent: _rowHeight,
                              itemCount: _retained.length,
                              itemBuilder: (_, index) => _row(
                                _retained[index],
                                ink,
                                accent,
                                isStandard,
                              ),
                            ),
                          ),
                        ],
                      );
                    },
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _row(
    GroupMemberDto? member,
    Color ink,
    Color accent,
    bool isStandard,
  ) {
    final rowKey = member == null
        ? LunaGroupMentionPicker.everyoneKey
        : LunaGroupMentionPicker.memberKey(member.cardId);
    final card = member == null
        ? null
        : LunaRustBridge.characterCard(member.cardId);
    final label = member?.nickname ?? '@${LunaGroupMentionController.everyone}';
    void pick() {
      HapticFeedback.selectionClick();
      widget.onPick(member);
    }

    final Widget content = Padding(
      padding: const EdgeInsets.symmetric(horizontal: 13),
      child: Row(
        spacing: 10,
        children: [
          if (member == null)
            SizedBox.square(
              dimension: 30,
              child: Center(child: LunaGlyph.everyone(color: accent, size: 23)),
            )
          else
            LunaCharacterAvatar(
              cardId: member.cardId,
              displayName: member.nickname,
              avatarPath: card?.avatarPath ?? '',
              adaptiveMonogram: true,
              size: 30,
            ),
          Expanded(
            child: Text(
              label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                color: member == null ? accent : ink,
                fontSize: 15,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
        ],
      ),
    );

    return Semantics(
      key: rowKey,
      label: label,
      hint: member == null ? '艾特全体成员' : null,
      button: true,
      excludeSemantics: true,
      onTap: pick,
      child: isStandard
          ? prism.PressSurface(
              fill: const Color(0x00000000),
              shape: prism.AppShape.all(14),
              childFills: true,
              onPressed: pick,
              child: content,
            )
          : LunaElasticPress(
              pressedScale: .982,
              child: GestureDetector(
                onTap: pick,
                behavior: HitTestBehavior.opaque,
                child: content,
              ),
            ),
    );
  }
}
