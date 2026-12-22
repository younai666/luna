import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_model_keys.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

class LunaModelKeyIsland extends StatefulWidget {
  const LunaModelKeyIsland({
    super.key,
    required this.scope,
    this.cardId,
    required this.controller,
    required this.fieldKey,
    this.enabled = true,
    this.onKeySelected,
  });

  static const toggleKey = Key('luna_model_keys_toggle');
  static const saveKey = Key('luna_model_keys_save');

  final LunaModelKeyScope scope;
  final String? cardId;
  final TextEditingController controller;
  final Key fieldKey;
  final bool enabled;
  final ValueChanged<String?>? onKeySelected;

  @override
  State<LunaModelKeyIsland> createState() => _LunaModelKeyIslandState();
}

class _LunaModelKeyIslandState extends State<LunaModelKeyIsland>
    with SingleTickerProviderStateMixin {
  TextStyle get _labelStyle => TextStyle(
    color: LunaBackdropStyle.glassForegroundOf(context),
    fontSize: 15,
    fontWeight: FontWeight.w600,
  );
  TextStyle get _previewStyle => TextStyle(
    color: LunaBackdropStyle.glassForegroundOf(context).withAlpha(0xBB),
    fontSize: 14,
  );

  late final AnimationController _motion;
  final _keyFocus = FocusNode();
  bool _open = false;
  bool _busy = false;
  bool _readFailed = false;
  bool _obscure = true;

  late final _cardId = widget.cardId ?? LunaRustBridge.activeCharacterCard.id;
  bool get _isImage => widget.scope == LunaModelKeyScope.image;
  bool get _editable => widget.enabled && !_busy;

  @override
  void initState() {
    super.initState();
    _motion = AnimationController(vsync: this)
      ..addListener(_handleMotionTick)
      ..addStatusListener(_releaseClosedMenu);
    unawaited(_load());
  }

  void _handleMotionTick() {
    if (mounted &&
        LunaThemeScope.surfaceStyleOf(context) ==
            LunaSurfaceStyle.liquidGlass) {
      LiquidGlassFastMotion.notifyLayoutShift();
    }
  }

  void _releaseClosedMenu(AnimationStatus status) {
    if (status == AnimationStatus.dismissed && !_open) setState(() {});
  }

  Future<void> _load() async {
    try {
      await LunaRustBridge.loadModelKeys(widget.scope);
      if (mounted && _readFailed) setState(() => _readFailed = false);
    } catch (_) {
      if (mounted) setState(() => _readFailed = true);
    }
  }

  @override
  void dispose() {
    _keyFocus.dispose();
    _motion
      ..removeListener(_handleMotionTick)
      ..removeStatusListener(_releaseClosedMenu)
      ..dispose();
    super.dispose();
  }

  void _expand(bool open) {
    if (!_editable || _open == open) return;
    if (!open) _keyFocus.unfocus();
    if (open && _readFailed) unawaited(_load());
    setState(() {
      _open = open;
      if (!open) _obscure = true;
    });
    LunaGlassMotion.settle(
      _motion,
      open ? 1 : 0,
      reverse: !open,
      disableAnimations: MediaQuery.disableAnimationsOf(context),
    );
  }

  Future<void> _edit(
    Future<void> Function() action, {
    required String failure,
    bool close = false,
  }) async {
    if (!_editable) return;
    HapticFeedback.selectionClick();
    setState(() => _busy = true);
    try {
      await action();
    } catch (error) {
      if (mounted) {
        showLunaToast(
          context,
          error is StateError ? error.message : failure,
          isError: true,
        );
      }
      return;
    } finally {
      if (mounted) setState(() => _busy = false);
    }
    if (mounted && close && widget.controller.text.trim().isEmpty) {
      _expand(false);
    }
  }

  Future<void> _save() async {
    final value = widget.controller.text;
    if (value.trim().isEmpty) return;
    await _edit(
      () async {
        final slot = await LunaRustBridge.saveModelKey(
          widget.scope,
          _cardId,
          value,
        );
        if (mounted) widget.onKeySelected?.call(slot);
        if (mounted && widget.controller.text == value) {
          widget.controller.clear();
        }
      },
      failure: '无法保存密钥',
      close: true,
    );
  }

  Future<void> _select(String? slot) => _edit(
    () async {
      await LunaRustBridge.selectModelKey(widget.scope, _cardId, slot);
      if (mounted) widget.onKeySelected?.call(slot);
    },
    failure: '无法切换密钥',
    close: true,
  );

  Future<void> _confirmRemove(LunaModelKeySelection keys, int index) async {
    final confirmed = await showLunaDestructiveConfirmation(
      context,
      title: '删除此密钥？',
      confirmLabel: '删除',
    );
    if (!mounted || !confirmed) return;
    final current = LunaRustBridge.modelKeySelection(widget.scope, _cardId);
    if (!identical(current?.previews, keys.previews)) return;
    await _edit(
      () => LunaRustBridge.removeModelKey(
        widget.scope,
        _cardId,
        keys.slotIds[index],
      ),
      failure: '无法删除密钥',
    );
  }

  Widget _choice(LunaModelKeySelection keys, int? index) {
    final selected = keys.activeIndex == index;
    final preview = index == null ? '复用文本密钥' : keys.previews[index];
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final Color checkColor = isStandard
        ? prism.Theme.of(context).colorScheme.primary
        : LunaBackdropStyle.glassForegroundOf(context);
    return SizedBox(
      height: 48,
      child: Row(
        children: [
          Expanded(
            child: Semantics(
              selected: selected,
              button: true,
              child: prism.PressSurface(
                fill: const Color(0x00000000),
                shape: prism.AppShape.all(prism.AppCorner.md),
                padding: const EdgeInsets.symmetric(horizontal: 18),
                selected: selected,
                inert: !_editable,
                onPressed: _editable
                    ? () => _select(index == null ? null : keys.slotIds[index])
                    : null,
                child: Row(
                  children: [
                    Expanded(
                      child: Text(
                        preview,
                        style: selected ? _labelStyle : _previewStyle,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                    SizedBox.square(
                      dimension: 16,
                      child: selected
                          ? LunaGlyph.check(size: 16, color: checkColor)
                          : null,
                    ),
                  ],
                ),
              ),
            ),
          ),
          if (index != null)
            IconButton(
              tooltip: '删除密钥',
              onPressed: _editable ? () => _confirmRemove(keys, index) : null,
              icon: LunaGlyph.trash(
                size: 16,
                color: LunaBackdropStyle.glassForegroundOf(context)
                    .withAlpha(0x88),
              ),
            )
          else
            const SizedBox(width: 48),
        ],
      ),
    );
  }

  Widget _menu(LunaModelKeySelection? keys) {
    final rows = (keys?.previews.length ?? 0) + (_isImage ? 1 : 0);
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        const LunaGlassCardDivider(),
        if (keys != null && rows != 0)
          SizedBox(
            height: math.min(rows, 4) * 48.0,
            child: ListView.builder(
              primary: false,
              padding: EdgeInsets.zero,
              itemExtent: 48,
              physics: rows > 4
                  ? const BouncingScrollPhysics()
                  : const NeverScrollableScrollPhysics(),
              itemCount: rows,
              itemBuilder: (context, index) => _choice(
                keys,
                _isImage && index == 0 ? null : index - (_isImage ? 1 : 0),
              ),
            ),
          ),
        if (keys != null && rows != 0) const LunaGlassCardDivider(),
        Padding(
          padding: const EdgeInsets.only(left: 18, right: 4, bottom: 3),
          child: Row(
            children: [
              Expanded(
                child: TextField(
                  key: widget.fieldKey,
                  focusNode: _keyFocus,
                  controller: widget.controller,
                  enabled: _open && _editable,
                  contextMenuBuilder: buildLunaTextMenu,
                  obscureText: _obscure,
                  autocorrect: false,
                  enableSuggestions: false,
                  textInputAction: TextInputAction.done,
                  style: _labelStyle,
                  decoration: InputDecoration(
                    isDense: true,
                    border: InputBorder.none,
                    hintText: '输入新密钥',
                    hintStyle: _previewStyle,
                  ),
                  onSubmitted: (_) => _save(),
                ),
              ),
              IconButton(
                tooltip: _obscure ? '显示密钥' : '隐藏密钥',
                onPressed: _editable
                    ? () => setState(() => _obscure = !_obscure)
                    : null,
                icon: LunaGlyph.eye(
                  size: 17,
                  obscured: _obscure,
                  color: LunaBackdropStyle.glassForegroundOf(context)
                      .withAlpha(0x99),
                ),
              ),
              ValueListenableBuilder<TextEditingValue>(
                valueListenable: widget.controller,
                builder: (context, value, _) => IconButton(
                  key: LunaModelKeyIsland.saveKey,
                  tooltip: '保存密钥',
                  onPressed: _editable && value.text.trim().isNotEmpty
                      ? _save
                      : null,
                  icon: LunaGlyph.plus(
                    size: 17,
                    color: _editable && value.text.trim().isNotEmpty
                        ? LunaBackdropStyle.glassForegroundOf(context)
                        : LunaBackdropStyle.glassForegroundOf(context)
                              .withAlpha(0x60),
                  ),
                ),
              ),
            ],
          ),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: LunaRustBridge.modelKeyPool(widget.scope),
      builder: (context, _) {
        final keys = LunaRustBridge.modelKeySelection(widget.scope, _cardId);
        final active = keys?.activeIndex;
        final preview = switch ((active, _readFailed)) {
          (final int index, _) => keys!.previews[index],
          (_, true) => '读取失败',
          _ => _isImage ? '复用文本密钥' : '未设置',
        };
        return LiquidGlassTransformScope(
          repaint: _motion,
          isFastTransition: () => _motion.isAnimating,
          child: LunaSurface(
            borderRadius: prism.AppCorner.xl,
            rimIntensity: .65,
            frostStrength: .39,
            rimAngleRad: -.24,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              mainAxisSize: MainAxisSize.min,
              children: [
                SizedBox(
                  height: 52,
                  child: Semantics(
                    expanded: _open,
                    child: LunaSettingsRow(
                      rowKey: LunaModelKeyIsland.toggleKey,
                      icon: (color) => LunaGlyph.key(size: 19, color: color),
                      title: 'API 密钥',
                      trailingText: preview,
                      verticalPadding: 0,
                      chevronProgress: _motion,
                      onTap: _editable ? () => _expand(!_open) : null,
                    ),
                  ),
                ),
                if (_open || !_motion.isDismissed)
                  SizeTransition(
                    sizeFactor: _motion,
                    alignment: Alignment.topCenter,
                    child: ExcludeSemantics(
                      excluding: !_open,
                      child: IgnorePointer(
                        ignoring: !_open,
                        child: RepaintBoundary(child: _menu(keys)),
                      ),
                    ),
                  ),
              ],
            ),
          ),
        );
      },
    );
  }
}
