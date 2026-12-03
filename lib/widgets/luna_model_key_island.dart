import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/physics.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_model_keys.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_text_menu.dart';

class LunaModelKeyIsland extends StatefulWidget {
  const LunaModelKeyIsland({
    super.key,
    required this.scope,
    required this.controller,
    required this.fieldKey,
    this.enabled = true,
  });

  static const toggleKey = Key('luna_model_keys_toggle');
  static const saveKey = Key('luna_model_keys_save');

  final LunaModelKeyScope scope;
  final TextEditingController controller;
  final Key fieldKey;
  final bool enabled;

  @override
  State<LunaModelKeyIsland> createState() => _LunaModelKeyIslandState();
}

class _LunaModelKeyIslandState extends State<LunaModelKeyIsland>
    with SingleTickerProviderStateMixin {
  static const _spring = SpringDescription(
    mass: 1,
    stiffness: 430,
    damping: 38,
  );
  static const _labelStyle = TextStyle(
    color: LunaColors.pureWhite,
    fontSize: 15,
    fontWeight: FontWeight.w600,
  );
  static const _previewStyle = TextStyle(
    color: Color(0xBBFFFFFF),
    fontSize: 14,
  );

  late final AnimationController _motion;
  final _keyFocus = FocusNode();
  bool _open = false;
  bool _busy = false;
  bool _readFailed = false;
  bool _obscure = true;

  bool get _isImage => widget.scope == LunaModelKeyScope.image;
  bool get _editable => widget.enabled && !_busy;

  @override
  void initState() {
    super.initState();
    _motion = AnimationController.unbounded(vsync: this, value: 0)
      ..addListener(LiquidGlassFastMotion.notifyLayoutShift);
    unawaited(_load());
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
      ..removeListener(LiquidGlassFastMotion.notifyLayoutShift)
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
    final target = open ? 1.0 : 0.0;
    if (MediaQuery.disableAnimationsOf(context)) {
      _motion.value = target;
    } else {
      _motion.animateWith(
        SpringSimulation(_spring, _motion.value, target, _motion.velocity),
      );
    }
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
    } catch (_) {
      if (mounted) showLunaToast(context, failure, isError: true);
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
        await LunaRustBridge.saveModelKey(widget.scope, value);
        if (mounted && widget.controller.text == value) {
          widget.controller.clear();
        }
      },
      failure: '无法保存密钥',
      close: true,
    );
  }

  Future<void> _select(int? index) => _edit(
    () => LunaRustBridge.selectModelKey(widget.scope, index),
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
    if (LunaRustBridge.modelKeySelection(widget.scope).value != keys) return;
    await _edit(
      () => LunaRustBridge.removeModelKey(widget.scope, index),
      failure: '无法删除密钥',
    );
  }

  Widget _choice(LunaModelKeySelection keys, int? index) {
    final selected = keys.activeIndex == index;
    final preview = index == null ? '复用文本密钥' : keys.previews[index];
    return SizedBox(
      height: 48,
      child: Row(
        children: [
          Expanded(
            child: Semantics(
              selected: selected,
              button: true,
              child: InkWell(
                onTap: _editable ? () => _select(index) : null,
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 18),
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
                      AnimatedOpacity(
                        opacity: selected ? 1.0 : 0.0,
                        duration: MediaQuery.disableAnimationsOf(context)
                            ? Duration.zero
                            : const Duration(milliseconds: 130),
                        child: const LunaGlyph.check(
                          size: 16,
                          color: Colors.white,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
          if (index != null)
            IconButton(
              tooltip: '删除密钥',
              onPressed: _editable ? () => _confirmRemove(keys, index) : null,
              icon: const LunaGlyph.trash(size: 16, color: Color(0x88FFFFFF)),
            ),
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
                  decoration: const InputDecoration(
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
                  color: const Color(0x99FFFFFF),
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
                        ? Colors.white
                        : Colors.white38,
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
    final reducedMotion = MediaQuery.disableAnimationsOf(context);
    return ValueListenableBuilder<LunaModelKeySelection?>(
      valueListenable: LunaRustBridge.modelKeySelection(widget.scope),
      builder: (context, keys, _) {
        final active = keys?.activeIndex;
        final preview = switch ((active, _readFailed)) {
          (final int index, _) => keys!.previews[index],
          (_, true) => '读取失败',
          _ => _isImage ? '复用文本密钥' : '未设置',
        };
        return LiquidGlassTransformScope(
          repaint: _motion,
          child: AnimatedBuilder(
            animation: _motion,
            child: _open || _motion.value > 0 ? _menu(keys) : null,
            builder: (context, menu) {
              final progress = _motion.value.clamp(0.0, 1.0);
              return LiquidGlassCard(
                borderRadius: 26 - 5 * progress,
                rimIntensity: .65,
                frostStrength: .39,
                rimAngleRad: -.24,
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    InkWell(
                      key: LunaModelKeyIsland.toggleKey,
                      onTap: _editable
                          ? () {
                              HapticFeedback.selectionClick();
                              _expand(!_open);
                            }
                          : null,
                      child: SizedBox(
                        height: 52,
                        child: Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 18),
                          child: Row(
                            children: [
                              const LunaGlyph.key(size: 19),
                              const SizedBox(width: 12),
                              const Text('API 密钥', style: _labelStyle),
                              const SizedBox(width: 12),
                              Expanded(
                                child: AnimatedSwitcher(
                                  duration: reducedMotion
                                      ? Duration.zero
                                      : const Duration(milliseconds: 150),
                                  layoutBuilder: (current, previous) => Stack(
                                    alignment: Alignment.centerRight,
                                    children: [...previous, ?current],
                                  ),
                                  child: Text(
                                    preview,
                                    key: ValueKey(preview),
                                    style: _previewStyle,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                  ),
                                ),
                              ),
                              const SizedBox(width: 10),
                              Transform.rotate(
                                angle: math.pi * (1 + progress) / 2,
                                child: const LunaGlyph.chevronRight(size: 15),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                    if (menu != null && progress > 0)
                      ClipRect(
                        child: Align(
                          alignment: Alignment.topCenter,
                          heightFactor: progress,
                          child: ExcludeSemantics(
                            excluding: !_open,
                            child: IgnorePointer(ignoring: !_open, child: menu),
                          ),
                        ),
                      ),
                  ],
                ),
              );
            },
          ),
        );
      },
    );
  }
}
