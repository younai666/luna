import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/chat_source.dart';
import 'package:luna/screens/memory/memory_style.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_switch.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

typedef MemoryEditResult = ({
  String content,
  bool pinned,
  bool remove,
  List<String> groups,
  bool restoreAutoImpression,
});

class MemoryEditorDialog extends StatefulWidget {
  const MemoryEditorDialog({
    super.key,
    required this.title,
    required this.content,
    this.impressionLimit,
    this.manualImpression = false,
    this.pinned = false,
    this.canRemove = false,
    this.review = false,
    this.detail,
  });

  final String title;
  final String content;
  final int? impressionLimit;
  final bool manualImpression;
  final bool pinned;
  final bool canRemove;
  final bool review;
  final NoteDetailDto? detail;

  @override
  State<MemoryEditorDialog> createState() => _MemoryEditorDialogState();
}

class _MemoryEditorDialogState extends State<MemoryEditorDialog> {
  late final _controller = TextEditingController(text: widget.content);
  late bool _pinned = widget.pinned;
  late final _groups = {
    for (final g in widget.detail?.audience ?? const <NoteAudienceDto>[])
      if (g.allowed) g.groupId,
  };
  bool _expanded = false;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _finish({bool remove = false, bool restoreAutoImpression = false}) {
    Navigator.of(context).pop<MemoryEditResult>((
      content: _controller.text.trim(),
      pinned: _pinned,
      remove: remove,
      groups: _groups.toList(),
      restoreAutoImpression: restoreAutoImpression,
    ));
  }

  @override
  Widget build(BuildContext context) {
    final bool isStandard = LunaSurface.isStandardOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color muted = memoryMuted(context);
    final Color accent = LunaSurface.accentOf(context);
    final Color onAccent = LunaSurface.onAccentOf(context);
    final Color cancelFill = isStandard
        ? LunaSurface.fieldFillOf(context)
        : const Color(0x00000000);
    final Color dangerFill = isStandard
        ? scheme.errorContainer
        : const Color(0x00000000);
    final Color dangerInk = isStandard ? scheme.onErrorContainer : foreground;

    final Widget content = SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(20, 18, 20, 14),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          Row(
            children: [
              Expanded(child: Text(widget.title, style: memorySectionStyle(context))),
              if (widget.impressionLimit != null && widget.manualImpression)
                prism.PressSurface(
                  fill: const Color(0x00000000),
                  shape: prism.AppShape.full,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 10,
                    vertical: 6,
                  ),
                  onPressed: () {
                    HapticFeedback.selectionClick();
                    _finish(restoreAutoImpression: true);
                  },
                  child: Text(
                    '恢复自动更新',
                    style: TextStyle(
                      color: isStandard ? accent : muted,
                      fontSize: 13,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ),
            ],
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _controller,
            contextMenuBuilder: buildLunaTextMenu,
            readOnly: widget.review,
            autofocus: !widget.review,
            cursorColor: accent,
            minLines: 2,
            maxLines: 5,
            style: memoryBodyStyle(context),
            decoration: LunaSurface.inputDecoration(
              context,
              contentPadding: const EdgeInsets.all(12),
            ),
          ),
          if (widget.impressionLimit case final limit?)
            Padding(
              padding: const EdgeInsets.only(top: 7),
              child: ValueListenableBuilder<TextEditingValue>(
                valueListenable: _controller,
                builder: (context, value, _) => Text(
                  memoryImpressionCount(value.text, limit),
                  textAlign: TextAlign.end,
                  style: TextStyle(
                    color: value.text.trim().runes.length > limit
                        ? lunaSettingsErrorColor(context)
                        : muted,
                    fontSize: 12,
                  ),
                ),
              ),
            )
          else if (!widget.review)
            Padding(
              padding: const EdgeInsets.only(top: 10),
              child: Align(
                alignment: Alignment.centerLeft,
                child: Semantics(
                  toggled: _pinned,
                  button: true,
                  child: prism.PressSurface(
                    fill: _pinned && isStandard
                        ? scheme.primaryContainer
                        : const Color(0x00000000),
                    shape: prism.AppShape.full,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 12,
                      vertical: 8,
                    ),
                    onPressed: () {
                      HapticFeedback.selectionClick();
                      setState(() => _pinned = !_pinned);
                    },
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        LunaGlyph.pin(
                          size: 16,
                          color: _pinned
                              ? (isStandard
                                    ? scheme.onPrimaryContainer
                                    : foreground)
                              : muted,
                          filled: _pinned,
                        ),
                        const SizedBox(width: 6),
                        Text(
                          '置顶记忆',
                          style: TextStyle(
                            color: _pinned
                                ? (isStandard
                                      ? scheme.onPrimaryContainer
                                      : foreground)
                                : foreground,
                            fontSize: 13.5,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          if (widget.detail case final detail?) ...[
            if (detail.previous case final old?)
              Padding(
                padding: const EdgeInsets.only(top: 10),
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    color: LunaSurface.fieldFillOf(context, glassAlpha: 0.06),
                    borderRadius: BorderRadius.circular(prism.AppCorner.md),
                  ),
                  child: Padding(
                    padding: const EdgeInsets.all(10),
                    child: Text(
                      '原记忆：$old',
                      style: memoryBodyStyle(context).copyWith(fontSize: 13.5),
                    ),
                  ),
                ),
              ),
            const SizedBox(height: 8),
            LunaSettingsRow(
              title: detail.source,
              icon: (c) => LunaGlyph.receipt(color: c),
              showChevron: detail.evidence != null,
              onTap: detail.evidence == null
                  ? null
                  : () => setState(() => _expanded = !_expanded),
            ),
            if (_expanded && detail.evidence != null)
              Padding(
                padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
                child: Text(
                  '「${detail.evidence}」',
                  style: memoryBodyStyle(context),
                ),
              ),
            if (_expanded &&
                detail.conversationId != null &&
                detail.messageId != null)
              LunaSettingsRow(
                title: '查看原消息',
                icon: (c) => LunaGlyph.bubble(color: c),
                onTap: () => showChatSource(
                  context,
                  detail.conversationId!,
                  detail.messageId!,
                  title: '记忆来源',
                ),
              ),
            if (detail.audience.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: ValueListenableBuilder<TextEditingValue>(
                  valueListenable: _controller,
                  builder: (context, value, _) {
                    if (value.text.trim() != widget.content) {
                      return Text(
                        '编辑后将撤销群聊授权',
                        style: memoryBodyStyle(context).copyWith(
                          color: muted,
                          fontSize: 13.5,
                        ),
                      );
                    }
                    return Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        if (detail.projection case final proj?)
                          Padding(
                            padding: const EdgeInsets.only(bottom: 6),
                            child: Text(
                              '可分享给群聊的摘要：$proj',
                              style: memoryBodyStyle(context).copyWith(
                                fontSize: 13.5,
                                color: muted,
                              ),
                            ),
                          ),
                        for (final (idx, g) in detail.audience.indexed) ...[
                          if (idx != 0) const LunaGlassCardDivider(),
                          Padding(
                            padding: const EdgeInsets.symmetric(vertical: 6),
                            child: Row(
                              children: [
                                Expanded(
                                  child: Text(
                                    g.name,
                                    style: memoryBodyStyle(context),
                                  ),
                                ),
                                LunaGlassSwitch(
                                  value: _groups.contains(g.groupId),
                                  semanticsLabel: '允许分享到${g.name}',
                                  onChanged: (v) => setState(() {
                                    if (v) {
                                      _groups.add(g.groupId);
                                    } else {
                                      _groups.remove(g.groupId);
                                    }
                                  }),
                                ),
                              ],
                            ),
                          ),
                        ],
                      ],
                    );
                  },
                ),
              ),
          ],
          const SizedBox(height: 12),
          Wrap(
            alignment: WrapAlignment.end,
            spacing: 8,
            runSpacing: 6,
            children: [
              if (widget.canRemove)
                prism.PressSurface(
                  fill: dangerFill,
                  shape: prism.AppShape.full,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 16,
                    vertical: 10,
                  ),
                  onPressed: () {
                    HapticFeedback.selectionClick();
                    _finish(remove: true);
                  },
                  child: Text(
                    '删除',
                    style: TextStyle(
                      color: dangerInk,
                      fontSize: 14,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
              prism.PressSurface(
                fill: cancelFill,
                shape: prism.AppShape.full,
                padding: const EdgeInsets.symmetric(
                  horizontal: 16,
                  vertical: 10,
                ),
                onPressed: () {
                  HapticFeedback.selectionClick();
                  Navigator.of(context).pop();
                },
                child: Text(
                  '取消',
                  style: TextStyle(
                    color: foreground,
                    fontSize: 14,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              if (!widget.review)
                ValueListenableBuilder<TextEditingValue>(
                  valueListenable: _controller,
                  builder: (context, value, _) {
                    final bool canSave = switch (widget.impressionLimit) {
                      final limit?
                          when value.text.trim().runes.length <= limit =>
                        true,
                      null
                          when value.text.trim().isNotEmpty &&
                              value.text.trim().runes.length <= 180 =>
                        true,
                      _ => false,
                    };
                    return prism.PressSurface(
                      fill: canSave
                          ? (isStandard ? accent : foreground.withAlpha(0x24))
                          : (isStandard
                                ? scheme.onSurface.withValues(alpha: 0.10)
                                : foreground.withAlpha(0x10)),
                      shape: prism.AppShape.full,
                      inert: !canSave,
                      showsHover: canSave,
                      padding: const EdgeInsets.symmetric(
                        horizontal: 18,
                        vertical: 10,
                      ),
                      onPressed: canSave
                          ? () {
                              HapticFeedback.selectionClick();
                              _finish();
                            }
                          : null,
                      child: Text(
                        '保存',
                        style: TextStyle(
                          color: canSave
                              ? (isStandard ? onAccent : foreground)
                              : muted.withValues(alpha: 0.55),
                          fontSize: 14,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    );
                  },
                ),
            ],
          ),
        ],
      ),
    );

    return memoryDialog(context, content);
  }
}
