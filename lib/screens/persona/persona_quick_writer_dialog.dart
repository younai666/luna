import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/customize_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

/// Structured draft returned by the lightweight one-sentence AI drafter.
typedef PersonaQuickDraftValues = ({
  String description,
  String characterSetting,
  String relationshipBaseline,
  String scene,
  String chatStyle,
});

/// Cohesive full-width card entry for "AI 一句话起草":
/// - Create / blank mode: calm two-line card right below the identity card.
/// - Edit mode: discreet single-row card placed at the bottom below `高级与备注`.
class PersonaQuickDraftBanner extends StatelessWidget {
  const PersonaQuickDraftBanner({
    super.key,
    required this.buttonKey,
    required this.prominent,
    required this.onPressed,
  });

  final Key buttonKey;
  final bool prominent;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) {
    final bool isStandard = LunaSurface.isStandardOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color mutedColor = isStandard
        ? scheme.onSurfaceVariant
        : foreground.withAlpha(0xA8);

    if (!prominent) {
      return LunaSurface(
        key: buttonKey,
        borderRadius: prism.AppCorner.xl,
        rimIntensity: 0.60,
        frostStrength: 0.38,
        rimAngleRad: 0.24,
        onTap: onPressed,
        padding: const EdgeInsets.symmetric(horizontal: 18.0, vertical: 14.0),
        child: Row(
          children: <Widget>[
            LunaGlyph.sparkleStar(size: 15.5, color: mutedColor),
            const SizedBox(width: 9.0),
            Expanded(
              child: Text(
                'AI 一句话重新起草',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  color: foreground.withValues(alpha: 0.88),
                  fontSize: 14.5,
                  fontWeight: FontWeight.w500,
                ),
              ),
            ),
            const SizedBox(width: 8.0),
            LunaGlyph.chevronRight(size: 16.0, color: mutedColor),
          ],
        ),
      );
    }

    return LunaSurface(
      key: buttonKey,
      borderRadius: prism.AppCorner.xl,
      rimIntensity: 0.60,
      frostStrength: 0.38,
      rimAngleRad: 0.24,
      onTap: onPressed,
      padding: const EdgeInsets.symmetric(horizontal: 18.0, vertical: 14.0),
      child: Row(
        children: <Widget>[
          Container(
            width: 34.0,
            height: 34.0,
            decoration: ShapeDecoration(
              color: isStandard
                  ? scheme.surfaceContainerHigh
                  : foreground.withValues(alpha: 0.09),
              shape: prism.AppShape.full,
            ),
            child: Center(
              child: LunaGlyph.sparkleStar(
                size: 16.0,
                color: mutedColor,
              ),
            ),
          ),
          const SizedBox(width: 12.0),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(
                  'AI 一句话起草',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: foreground,
                    fontSize: 15.0,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: 2.0),
                Text(
                  '输入一个念头，自动起草整张角色卡',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(color: mutedColor, fontSize: 12.5),
                ),
              ],
            ),
          ),
          const SizedBox(width: 8.0),
          LunaGlyph.chevronRight(size: 16.0, color: mutedColor),
        ],
      ),
    );
  }
}

/// Mobile-friendly one-sentence AI character drafter with segmented read-only
/// preview and one-tap apply (never five giant text fields inside a modal).
class PersonaQuickWriterDialog extends StatefulWidget {
  const PersonaQuickWriterDialog({
    super.key,
    required this.cardId,
    required this.name,
  });

  static const Key dialogKey = Key('luna_persona_quick_writer_dialog');
  static const Key hintFieldKey = Key('luna_persona_quick_writer_hint');
  static const Key generateButtonKey = Key(
    'luna_persona_quick_writer_generate',
  );
  static const Key applyButtonKey = Key('luna_persona_quick_writer_apply');
  static const Key configureModelKey = Key(
    'luna_persona_quick_writer_configure_model',
  );

  final String? cardId;
  final String name;

  @override
  State<PersonaQuickWriterDialog> createState() =>
      _PersonaQuickWriterDialogState();
}

class _PersonaQuickWriterDialogState extends State<PersonaQuickWriterDialog> {
  static const List<String> _segmentLabels = <String>['人设', '关系', '场景', '风格'];

  final TextEditingController _hintController = TextEditingController();
  bool _generating = false;
  bool _dismissed = false;
  int _selectedSegment = 0;
  String _lastHint = '';
  PersonaQuickDraftValues? _draft;
  String? _usedModel;
  String? _errorText;
  int? _activeRequestId;

  @override
  void dispose() {
    _cancelRequest();
    _hintController.dispose();
    super.dispose();
  }

  void _cancelRequest() {
    LunaRustBridge.cancelRequest(_activeRequestId);
    _activeRequestId = null;
  }

  String _summarizeDraft(PersonaQuickDraftValues draft) => [
    if (draft.description.trim().isNotEmpty) '简介：${draft.description.trim()}',
    if (draft.characterSetting.trim().isNotEmpty)
      '人设：${draft.characterSetting.trim()}',
    if (draft.relationshipBaseline.trim().isNotEmpty)
      '关系：${draft.relationshipBaseline.trim()}',
    if (draft.scene.trim().isNotEmpty) '场景：${draft.scene.trim()}',
    if (draft.chatStyle.trim().isNotEmpty) '风格：${draft.chatStyle.trim()}',
  ].join('\n');

  String _segmentText(PersonaQuickDraftValues draft) => switch (_selectedSegment) {
    0 => draft.characterSetting.trim(),
    1 => draft.relationshipBaseline.trim(),
    2 => draft.scene.trim(),
    _ => draft.chatStyle.trim(),
  };

  Future<void> _generate() async {
    final String hint = _hintController.text.trim();
    if (_generating || hint.isEmpty) return;
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    setState(() {
      _generating = true;
      _errorText = null;
    });
    final bool wantsAlternative = _draft != null && hint == _lastHint;
    final String? previousSummary = wantsAlternative
        ? _summarizeDraft(_draft!)
        : null;
    try {
      await LunaRustBridge.ensureInitialized();
      if (!mounted || _dismissed) return;
      final requestId = _activeRequestId = LunaRustBridge.beginRequest();
      final result = await LunaRustBridge.generateQuickCharacterDraft(
        cardId: widget.cardId,
        name: widget.name,
        ideaHint: hint,
        previousSummary: previousSummary,
        requestId: requestId,
      );
      if (!mounted || _dismissed) return;
      if (result.ok) {
        setState(() {
          _draft = (
            description: result.description.trim(),
            characterSetting: result.characterSetting.trim(),
            relationshipBaseline: result.relationshipBaseline.trim(),
            scene: result.scene.trim(),
            chatStyle: result.chatStyle.trim(),
          );
          _selectedSegment = 0;
          _lastHint = hint;
          _usedModel = result.usedModel.trim().isEmpty
              ? null
              : result.usedModel.trim();
        });
      } else {
        setState(() {
          _errorText = result.errorMessage.trim().isNotEmpty
              ? result.errorMessage.trim()
              : '起草失败，请稍后重试';
        });
      }
    } catch (error) {
      if (mounted && !_dismissed) setState(() => _errorText = '$error');
    } finally {
      _cancelRequest();
      if (mounted && !_dismissed) setState(() => _generating = false);
    }
  }

  void _apply() {
    final PersonaQuickDraftValues? draft = _draft;
    if (draft == null) return;
    HapticFeedback.selectionClick();
    Navigator.of(context).pop(draft);
  }

  void _openModelConfig() {
    HapticFeedback.selectionClick();
    final String targetCardId =
        widget.cardId ?? LunaRustBridge.activeCharacterCard.id;
    final NavigatorState navigator = Navigator.of(context);
    navigator.pop();
    navigator.push<void>(
      LunaGlassPageRoute<void>(
        builder: (_) => TextModelConfigScreen(cardId: targetCardId),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final bool isStandard = LunaSurface.isStandardOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color mutedInk = isStandard
        ? scheme.onSurfaceVariant
        : foreground.withValues(alpha: 0.68);
    final Color accent = LunaSurface.accentOf(context);
    final Color onAccent = LunaSurface.onAccentOf(context);
    final Color secondaryFill = LunaSurface.fieldFillOf(
      context,
      glassAlpha: 0.12,
    );
    final PersonaQuickDraftValues? draft = _draft;

    return PopScope<PersonaQuickDraftValues>(
      onPopInvokedWithResult: (didPop, _) {
        if (didPop) {
          _dismissed = true;
          _cancelRequest();
        }
      },
      child: Dialog(
        key: PersonaQuickWriterDialog.dialogKey,
        backgroundColor: Colors.transparent,
        insetPadding: const EdgeInsets.symmetric(
          horizontal: 18.0,
          vertical: 16.0,
        ),
        constraints: const BoxConstraints(maxWidth: 440.0),
        child: LunaSurface.floatingPanel(
          context,
          glassRadius: 28.0,
          frostStrength: 0.36,
          rimIntensity: 0.72,
          child: SingleChildScrollView(
            padding: const EdgeInsets.fromLTRB(20.0, 20.0, 20.0, 16.0),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    LunaGlyph.sparkleStar(
                      size: 18.0,
                      color: accent,
                      filled: true,
                    ),
                    const SizedBox(width: 8.0),
                    Expanded(
                      child: Text(
                        'AI 一句话起草',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          color: foreground,
                          fontSize: 17.0,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                    ),
                    if (_usedModel != null) ...<Widget>[
                      const SizedBox(width: 8.0),
                      Flexible(
                        child: Text(
                          _usedModel!,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          textAlign: TextAlign.end,
                          style: TextStyle(
                            color: mutedInk.withValues(alpha: 0.8),
                            fontSize: 11.5,
                          ),
                        ),
                      ),
                    ],
                  ],
                ),
                const SizedBox(height: 6.0),
                Text(
                  '说说「${widget.name}」的职业、脾气或一个日常画面。',
                  style: TextStyle(color: mutedInk, fontSize: 12.8),
                ),
                const SizedBox(height: 12.0),
                TextField(
                  key: PersonaQuickWriterDialog.hintFieldKey,
                  controller: _hintController,
                  readOnly: _generating,
                  cursorColor: accent,
                  contextMenuBuilder: buildLunaTextMenu,
                  minLines: 2,
                  maxLines: 4,
                  style: TextStyle(color: foreground, fontSize: 14.0),
                  decoration: LunaSurface.inputDecoration(
                    context,
                    glassAlpha: 0.09,
                    contentPadding: const EdgeInsets.symmetric(
                      horizontal: 13.0,
                      vertical: 11.0,
                    ),
                    hintText: '例如：在老城区修旧钟表的安静邻居，爱泡乌龙茶，熟了会冷幽默吐槽',
                    hintStyle: TextStyle(color: mutedInk, fontSize: 13.2),
                  ),
                ),
                LunaGlassReveal(
                  child: (_generating || _errorText != null || draft != null)
                      ? Padding(
                          padding: const EdgeInsets.only(top: 14.0),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: <Widget>[
                              if (_generating)
                                Padding(
                                  padding: const EdgeInsets.symmetric(
                                    vertical: 10.0,
                                  ),
                                  child: Text(
                                    '正在起草角色素描…',
                                    style: TextStyle(
                                      color: mutedInk,
                                      fontSize: 13.5,
                                    ),
                                  ),
                                ),
                              if (_errorText != null)
                                Padding(
                                  padding: const EdgeInsets.only(bottom: 8.0),
                                  child: Column(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.start,
                                    children: <Widget>[
                                      Text(
                                        _errorText!,
                                        style: TextStyle(
                                          color: lunaSettingsErrorColor(
                                            context,
                                          ),
                                          fontSize: 13.0,
                                          height: 1.4,
                                        ),
                                      ),
                                      if (_errorText!.contains('请先配置文本模型')) ...[
                                        const SizedBox(height: 8.0),
                                        prism.PressSurface(
                                          key: PersonaQuickWriterDialog.configureModelKey,
                                          fill: secondaryFill,
                                          shape: prism.AppShape.full,
                                          padding: const EdgeInsets.symmetric(
                                            horizontal: 12.0,
                                            vertical: 6.5,
                                          ),
                                          onPressed: _openModelConfig,
                                          child: Text(
                                            '去配置',
                                            style: TextStyle(
                                              color: accent,
                                              fontSize: 12.8,
                                              fontWeight: FontWeight.w600,
                                            ),
                                          ),
                                        ),
                                      ],
                                    ],
                                  ),
                                ),
                              if (draft != null && !_generating) ...<Widget>[
                                if (draft.description.isNotEmpty) ...<Widget>[
                                  Text(
                                    draft.description,
                                    maxLines: 2,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      color: mutedInk,
                                      fontSize: 12.6,
                                      height: 1.4,
                                    ),
                                  ),
                                  const SizedBox(height: 10.0),
                                ],
                                LunaSlidingLiquidSegment(
                                  labels: _segmentLabels,
                                  selectedIndex: _selectedSegment,
                                  accent: accent,
                                  onSelected: (index) =>
                                      setState(() => _selectedSegment = index),
                                ),
                                const SizedBox(height: 10.0),
                                DecoratedBox(
                                  decoration: ShapeDecoration(
                                    color: LunaSurface.fieldFillOf(
                                      context,
                                      glassAlpha: 0.08,
                                    ),
                                    shape: prism.AppShape.all(
                                      prism.AppCorner.lg,
                                    ),
                                  ),
                                  child: ConstrainedBox(
                                    constraints: const BoxConstraints(
                                      minHeight: 84.0,
                                      maxHeight: 190.0,
                                    ),
                                    child: SingleChildScrollView(
                                      padding: const EdgeInsets.all(13.0),
                                      child: Text(
                                        _segmentText(draft).isEmpty
                                            ? '（此项留空，填入后可自行补充）'
                                            : _segmentText(draft),
                                        style: TextStyle(
                                          color: _segmentText(draft).isEmpty
                                              ? mutedInk
                                              : foreground,
                                          fontSize: 13.6,
                                          height: 1.52,
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                              ],
                            ],
                          ),
                        )
                      : null,
                ),
                const SizedBox(height: 14.0),
                Wrap(
                  alignment: WrapAlignment.end,
                  spacing: 8.0,
                  runSpacing: 8.0,
                  children: <Widget>[
                    prism.PressSurface(
                      fill: const Color(0x00000000),
                      shape: prism.AppShape.full,
                      inkColor: foreground,
                      padding: const EdgeInsets.symmetric(
                        horizontal: 14.0,
                        vertical: 9.0,
                      ),
                      onPressed: () {
                        HapticFeedback.selectionClick();
                        Navigator.of(context).pop();
                      },
                      child: Text(
                        '取消',
                        style: TextStyle(
                          color: mutedInk,
                          fontSize: 13.8,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                    ValueListenableBuilder<TextEditingValue>(
                      valueListenable: _hintController,
                      builder: (context, value, _) {
                        final String currentHint = value.text.trim();
                        final bool canGenerate =
                            !_generating && currentHint.isNotEmpty;
                        final String label = _generating
                            ? '起草中…'
                            : draft == null
                            ? '开始起草'
                            : currentHint == _lastHint
                            ? '换一版'
                            : '重新起草';
                        return prism.PressSurface(
                          key: PersonaQuickWriterDialog.generateButtonKey,
                          fill: secondaryFill,
                          shape: prism.AppShape.full,
                          inert: !canGenerate,
                          showsHover: canGenerate,
                          padding: const EdgeInsets.symmetric(
                            horizontal: 15.0,
                            vertical: 9.0,
                          ),
                          onPressed: canGenerate ? _generate : null,
                          child: Text(
                            label,
                            style: TextStyle(
                              color: canGenerate ? foreground : mutedInk,
                              fontSize: 13.8,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        );
                      },
                    ),
                    if (draft != null && !_generating)
                      prism.PressSurface(
                        key: PersonaQuickWriterDialog.applyButtonKey,
                        fill: accent,
                        shape: prism.AppShape.full,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 16.0,
                          vertical: 9.0,
                        ),
                        onPressed: _apply,
                        child: Text(
                          '一键填入',
                          style: TextStyle(
                            color: onAccent,
                            fontSize: 13.8,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ),
                  ],
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
