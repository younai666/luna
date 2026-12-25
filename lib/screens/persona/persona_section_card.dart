import 'package:flutter/material.dart';

import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

/// Top-bar trailing actions for [PersonaScreen] (optional export + save).
class PersonaHeaderTrailing extends StatelessWidget {
  const PersonaHeaderTrailing({
    super.key,
    required this.isCreating,
    required this.exportButtonKey,
    required this.saveButtonKey,
    required this.onExport,
    required this.onSave,
  });

  final bool isCreating;
  final Key exportButtonKey;
  final Key saveButtonKey;
  final VoidCallback onExport;
  final VoidCallback onSave;

  @override
  Widget build(BuildContext context) => Row(
    mainAxisSize: MainAxisSize.min,
    children: <Widget>[
      if (!isCreating) ...<Widget>[
        LiquidGlassCircleButton(
          key: exportButtonKey,
          size: 46.0,
          rimIntensity: 0.68,
          rimAngleRad: 0.34,
          semanticsLabel: '导出此卡',
          onTap: onExport,
          child: Builder(
            builder: (ctx) => LunaGlyph.unarchive(
              size: 19.0,
              color: LunaBackdropStyle.glassForegroundOf(ctx),
            ),
          ),
        ),
        const SizedBox(width: 6.0),
      ],
      lunaSettingsSaveButton(
        key: saveButtonKey,
        semanticsLabel: isCreating ? '确认添加角色' : '保存角色卡',
        onTap: onSave,
      ),
    ],
  );
}

/// Unified minimalist grouped card for a single multiline persona section.
class PersonaSectionCard extends StatelessWidget {
  const PersonaSectionCard({
    super.key,
    required this.fieldKey,
    required this.title,
    required this.controller,
    required this.hint,
    required this.minLines,
    required this.maxLines,
    this.badge,
    this.trailing,
    this.rimAngleRad = 0.0,
  });

  final Key fieldKey;
  final String title;
  final String? badge;
  final Widget? trailing;
  final TextEditingController controller;
  final String hint;
  final int minLines;
  final int maxLines;
  final double rimAngleRad;

  @override
  Widget build(BuildContext context) => LunaSurface(
    borderRadius: prism.AppCorner.xl,
    rimIntensity: 0.60,
    frostStrength: 0.38,
    rimAngleRad: rimAngleRad,
    child: PersonaMultilineField(
      fieldKey: fieldKey,
      title: title,
      badge: badge,
      trailing: trailing,
      controller: controller,
      hint: hint,
      minLines: minLines,
      maxLines: maxLines,
    ),
  );
}

/// Shared section header + borderless multiline input used inside persona cards.
class PersonaMultilineField extends StatelessWidget {
  const PersonaMultilineField({
    super.key,
    required this.fieldKey,
    required this.title,
    required this.controller,
    required this.hint,
    required this.minLines,
    required this.maxLines,
    this.badge,
    this.trailing,
    this.padding = const EdgeInsets.fromLTRB(18.0, 16.0, 18.0, 16.0),
  });

  final Key fieldKey;
  final String title;
  final String? badge;
  final Widget? trailing;
  final TextEditingController controller;
  final String hint;
  final int minLines;
  final int maxLines;
  final EdgeInsetsGeometry padding;

  @override
  Widget build(BuildContext context) {
    final bool isStandard = LunaSurface.isStandardOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color mutedColor = isStandard
        ? scheme.onSurfaceVariant
        : foreground.withAlpha(0x94);
    final Color hintColor = isStandard
        ? scheme.onSurfaceVariant.withValues(alpha: 0.72)
        : foreground.withAlpha(0x9E);

    return Padding(
      padding: padding,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Row(
            children: <Widget>[
              Expanded(
                child: Row(
                  children: <Widget>[
                    Flexible(
                      child: Text(
                        title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          color: foreground,
                          fontSize: 15.0,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                    if (badge != null) ...<Widget>[
                      const SizedBox(width: 7.0),
                      Text(
                        badge!,
                        style: TextStyle(
                          color: mutedColor,
                          fontSize: 12.0,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                    ],
                  ],
                ),
              ),
              if (trailing != null) ...<Widget>[
                const SizedBox(width: 8.0),
                trailing!,
              ],
            ],
          ),
          const SizedBox(height: 10.0),
          TextField(
            contextMenuBuilder: buildLunaTextMenu,
            key: fieldKey,
            controller: controller,
            minLines: minLines,
            maxLines: maxLines,
            keyboardType: TextInputType.multiline,
            style: TextStyle(color: foreground, fontSize: 14.0, height: 1.54),
            decoration: InputDecoration(
              isDense: true,
              border: InputBorder.none,
              contentPadding: EdgeInsets.zero,
              hintText: hint,
              hintStyle: TextStyle(color: hintColor, fontSize: 13.6),
            ),
          ),
        ],
      ),
    );
  }
}

/// Quiet text-level trigger for single-section AI writers inside the spec card.
class PersonaAiChipButton extends StatelessWidget {
  const PersonaAiChipButton({
    super.key,
    required this.buttonKey,
    required this.label,
    required this.onPressed,
    this.semanticsLabel,
  });

  final Key buttonKey;
  final String label;
  final VoidCallback onPressed;
  final String? semanticsLabel;

  @override
  Widget build(BuildContext context) {
    final bool isStandard = LunaSurface.isStandardOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color mutedColor = isStandard
        ? scheme.onSurfaceVariant
        : foreground.withAlpha(0xB4);

    return Semantics(
      button: true,
      label: semanticsLabel ?? label,
      child: prism.PressSurface(
        key: buttonKey,
        fill: const Color(0x00000000),
        shape: prism.AppShape.full,
        inkColor: foreground,
        padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 4.0),
        onPressed: onPressed,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            LunaGlyph.sparkleStar(size: 12.5, color: mutedColor),
            const SizedBox(width: 4.0),
            Text(
              label,
              style: TextStyle(
                color: mutedColor,
                fontSize: 12.5,
                fontWeight: FontWeight.w500,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Smoothly collapsible typography-only card used for secondary fields ("高级与备注").
class PersonaCollapsibleCard extends StatelessWidget {
  const PersonaCollapsibleCard({
    super.key,
    required this.toggleKey,
    required this.title,
    required this.expanded,
    required this.hasContent,
    required this.onToggle,
    required this.child,
    this.rimAngleRad = 0.88,
  });

  final Key toggleKey;
  final String title;
  final bool expanded;
  final bool hasContent;
  final VoidCallback onToggle;
  final Widget child;
  final double rimAngleRad;

  @override
  Widget build(BuildContext context) {
    final bool isStandard = LunaSurface.isStandardOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color mutedColor = isStandard
        ? scheme.onSurfaceVariant
        : foreground.withAlpha(0x9E);
    final Duration duration = LunaGlassMotion.shortDuration(context);

    return LunaSurface(
      borderRadius: prism.AppCorner.xl,
      rimIntensity: 0.60,
      frostStrength: 0.38,
      rimAngleRad: rimAngleRad,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          prism.PressSurface(
            key: toggleKey,
            fill: const Color(0x00000000),
            shape: const RoundedRectangleBorder(),
            inkColor: foreground,
            onPressed: onToggle,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(18.0, 15.0, 16.0, 15.0),
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: Text(
                      title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        color: foreground,
                        fontSize: 15.0,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                  if (!expanded && hasContent) ...<Widget>[
                    Text(
                      '已填写',
                      style: TextStyle(
                        color: mutedColor,
                        fontSize: 12.0,
                        fontWeight: FontWeight.w500,
                      ),
                    ),
                    const SizedBox(width: 6.0),
                  ],
                  AnimatedRotation(
                    turns: expanded ? 0.5 : 0.0,
                    duration: duration,
                    curve: LunaGlassMotion.ease,
                    child: LunaGlyph.expand(size: 18.0, color: mutedColor),
                  ),
                ],
              ),
            ),
          ),
          LunaGlassReveal(
            child: expanded
                ? Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[const LunaGlassCardDivider(), child],
                  )
                : null,
          ),
        ],
      ),
    );
  }
}

/// Combined collapsible "高级与备注" fields (advanced instructions + local marks).
class PersonaAdvancedFields extends StatelessWidget {
  const PersonaAdvancedFields({
    super.key,
    required this.advancedFieldKey,
    required this.marksFieldKey,
    required this.advancedController,
    required this.marksController,
  });

  final Key advancedFieldKey;
  final Key marksFieldKey;
  final TextEditingController advancedController;
  final TextEditingController marksController;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: <Widget>[
      PersonaMultilineField(
        fieldKey: advancedFieldKey,
        title: '高级自定义指令',
        controller: advancedController,
        hint: '扮演边界、禁止事项或额外引导词…',
        minLines: 2,
        maxLines: 6,
        padding: const EdgeInsets.fromLTRB(18.0, 15.0, 18.0, 15.0),
      ),
      const LunaGlassCardDivider(),
      PersonaMultilineField(
        fieldKey: marksFieldKey,
        title: '个人备注',
        controller: marksController,
        hint: '仅本地记录，不会发给模型…',
        minLines: 1,
        maxLines: 4,
        padding: const EdgeInsets.fromLTRB(18.0, 15.0, 18.0, 16.0),
      ),
    ],
  );
}

/// Holds the nine persona text controllers and derived draft checks.
class PersonaDraftControllers {
  PersonaDraftControllers({
    required CharacterCardDto? active,
    required String scene,
  }) : name = TextEditingController(text: active?.name),
       remark = TextEditingController(text: active?.remarkName),
       description = TextEditingController(text: active?.description),
       setting = TextEditingController(text: active?.characterSetting),
       relationship = TextEditingController(text: active?.relationshipBaseline),
       scene = TextEditingController(text: scene),
       chatStyle = TextEditingController(text: active?.chatStyle),
       advanced = TextEditingController(text: active?.advancedPrompt),
       marks = TextEditingController(text: active?.marks);

  final TextEditingController name;
  final TextEditingController remark;
  final TextEditingController description;
  final TextEditingController setting;
  final TextEditingController relationship;
  final TextEditingController scene;
  final TextEditingController chatStyle;
  final TextEditingController advanced;
  final TextEditingController marks;

  late final List<TextEditingController> all = <TextEditingController>[
    name,
    remark,
    description,
    setting,
    relationship,
    scene,
    chatStyle,
    advanced,
    marks,
  ];
  late final Listenable namePreview = Listenable.merge(<Listenable>[
    name,
    remark,
  ]);

  bool get hasAdvancedContent =>
      advanced.text.trim().isNotEmpty || marks.text.trim().isNotEmpty;

  bool get isPersonaBlank =>
      setting.text.trim().isEmpty &&
      relationship.text.trim().isEmpty &&
      scene.text.trim().isEmpty &&
      chatStyle.text.trim().isEmpty;

  String digest(String avatarPath) =>
      <String>[...all.map((c) => c.text), avatarPath].join('\u0000');

  void load(CharacterCardDto card, String sceneText) {
    name.text = card.name;
    remark.text = card.remarkName;
    description.text = card.description;
    setting.text = card.characterSetting;
    relationship.text = card.relationshipBaseline;
    scene.text = sceneText;
    chatStyle.text = card.chatStyle;
    advanced.text = card.advancedPrompt;
    marks.text = card.marks;
  }

  CharacterCardDto toCard({
    required String id,
    required String resolvedName,
    required String openingStatement,
    required String avatarPath,
    required bool isDefault,
  }) => CharacterCardDto(
    id: id,
    name: resolvedName,
    remarkName: remark.text,
    description: description.text,
    characterSetting: setting.text,
    relationshipBaseline: relationship.text,
    openingStatement: openingStatement,
    chatStyle: chatStyle.text,
    advancedPrompt: advanced.text,
    marks: marks.text,
    avatarPath: avatarPath,
    isDefault: isDefault,
    scene: scene.text,
  );

  void applyQuickDraft({
    required String descriptionText,
    required String settingText,
    required String relationshipText,
    required String sceneText,
    required String styleText,
  }) {
    if (descriptionText.isNotEmpty) description.text = descriptionText;
    if (settingText.isNotEmpty) setting.text = settingText;
    if (relationshipText.isNotEmpty) relationship.text = relationshipText;
    if (sceneText.isNotEmpty) scene.text = sceneText;
    if (styleText.isNotEmpty) chatStyle.text = styleText;
  }

  void dispose() {
    for (final c in all) {
      c.dispose();
    }
  }
}

/// Main calm 3-card layout for the single-page persona editor.
class PersonaFormCards extends StatelessWidget {
  const PersonaFormCards({
    super.key,
    required this.identityCard,
    required this.quickBanner,
    required this.quickBannerProminent,
    required this.controllers,
    required this.promptFieldKey,
    required this.relationshipFieldKey,
    required this.sceneFieldKey,
    required this.chatStyleFieldKey,
    required this.aiPersonaButtonKey,
    required this.aiSceneButtonKey,
    required this.advancedToggleKey,
    required this.advancedFieldKey,
    required this.marksFieldKey,
    required this.advancedExpanded,
    required this.isCreating,
    required this.isSaving,
    required this.confirmCreateKey,
    required this.onAiPersona,
    required this.onAiScene,
    required this.onToggleAdvanced,
    required this.onConfirmCreate,
  });

  final Widget identityCard;
  final Widget quickBanner;
  final bool quickBannerProminent;
  final PersonaDraftControllers controllers;
  final Key promptFieldKey;
  final Key relationshipFieldKey;
  final Key sceneFieldKey;
  final Key chatStyleFieldKey;
  final Key aiPersonaButtonKey;
  final Key aiSceneButtonKey;
  final Key advancedToggleKey;
  final Key advancedFieldKey;
  final Key marksFieldKey;
  final Key confirmCreateKey;
  final bool advancedExpanded;
  final bool isCreating;
  final bool isSaving;
  final VoidCallback onAiPersona;
  final VoidCallback onAiScene;
  final VoidCallback onToggleAdvanced;
  final VoidCallback onConfirmCreate;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: <Widget>[
      identityCard,
      if (quickBannerProminent) ...<Widget>[
        const SizedBox(height: 14.0),
        quickBanner,
      ],
      const SizedBox(height: 14.0),
      LunaSurface(
        borderRadius: prism.AppCorner.xl,
        rimIntensity: 0.60,
        frostStrength: 0.38,
        rimAngleRad: 0.56,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            PersonaMultilineField(
              fieldKey: promptFieldKey,
              title: '核心人设',
              trailing: PersonaAiChipButton(
                buttonKey: aiPersonaButtonKey,
                label: '帮写',
                semanticsLabel: 'AI 帮写人设',
                onPressed: onAiPersona,
              ),
              controller: controllers.setting,
              hint: '身份、性格底色与两三个具体生活切面…',
              minLines: 5,
              maxLines: 12,
            ),
            const LunaGlassCardDivider(),
            PersonaMultilineField(
              fieldKey: relationshipFieldKey,
              title: '私聊关系起点',
              badge: '选填',
              controller: controllers.relationship,
              hint: '例如：刚认识的邻居，熟了会互损；不喜被替做决定（会随相处自然变化）',
              minLines: 2,
              maxLines: 6,
            ),
            const LunaGlassCardDivider(),
            PersonaMultilineField(
              fieldKey: sceneFieldKey,
              title: '生活场景',
              badge: '选填',
              trailing: PersonaAiChipButton(
                buttonKey: aiSceneButtonKey,
                label: '帮写',
                semanticsLabel: 'AI 帮写场景',
                onPressed: onAiScene,
              ),
              controller: controllers.scene,
              hint: '常驻环境、常去地点与平日/周末大致节奏…',
              minLines: 3,
              maxLines: 10,
            ),
            const LunaGlassCardDivider(),
            PersonaMultilineField(
              fieldKey: chatStyleFieldKey,
              title: '说话风格',
              controller: controllers.chatStyle,
              hint: '口吻、长短节奏，也可附上两三句 TA 平时会说的随口短句…',
              minLines: 3,
              maxLines: 7,
            ),
          ],
        ),
      ),
      const SizedBox(height: 14.0),
      PersonaCollapsibleCard(
        toggleKey: advancedToggleKey,
        title: '高级与备注',
        expanded: advancedExpanded,
        hasContent: controllers.hasAdvancedContent,
        onToggle: onToggleAdvanced,
        child: PersonaAdvancedFields(
          advancedFieldKey: advancedFieldKey,
          marksFieldKey: marksFieldKey,
          advancedController: controllers.advanced,
          marksController: controllers.marks,
        ),
      ),
      if (!quickBannerProminent) ...<Widget>[
        const SizedBox(height: 14.0),
        quickBanner,
      ],
      if (isCreating) ...<Widget>[
        const SizedBox(height: 18.0),
        PersonaConfirmCreateButton(
          key: confirmCreateKey,
          saving: isSaving,
          onTap: onConfirmCreate,
        ),
      ],
    ],
  );
}

/// Primary bottom CTA used when creating a new character card.
class PersonaConfirmCreateButton extends StatelessWidget {
  const PersonaConfirmCreateButton({
    super.key,
    required this.saving,
    required this.onTap,
  });

  final bool saving;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final bool isStandard = LunaSurface.isStandardOf(context);
    final Color ctaInk = isStandard
        ? prism.Theme.of(context).colorScheme.onPrimary
        : LunaBackdropStyle.glassForegroundOf(context);
    return LunaSurface(
      borderRadius: prism.AppCorner.xl,
      selected: isStandard,
      fillsSelection: isStandard,
      borderSide: isStandard ? BorderSide.none : null,
      rimIntensity: 0.68,
      frostStrength: 0.42,
      rimAngleRad: -0.48,
      onTap: saving ? null : onTap,
      padding: const EdgeInsets.symmetric(horizontal: 18.0, vertical: 15.0),
      child: Row(
        mainAxisAlignment: MainAxisAlignment.center,
        children: <Widget>[
          LunaGlyph.check(size: 17.5, color: ctaInk),
          const SizedBox(width: 8.0),
          Text(
            saving ? '正在添加…' : '确认添加',
            style: TextStyle(
              color: ctaInk,
              fontSize: 15.5,
              fontWeight: FontWeight.w600,
            ),
          ),
        ],
      ),
    );
  }
}

/// Gentle unsaved-draft confirmation dialog shown when backing out with edits.
Future<bool> showPersonaDiscardDialog(BuildContext context) async {
  final bool? discard = await showLunaGlassPopup<bool>(
    context,
    builder: (dialog) {
      final bool isStandard = LunaSurface.isStandardOf(dialog);
      final prism.ColorScheme scheme = prism.Theme.of(dialog).colorScheme;
      final Color fg = LunaBackdropStyle.glassForegroundOf(dialog);
      return Dialog(
        backgroundColor: Colors.transparent,
        elevation: 0,
        insetPadding: const EdgeInsets.symmetric(horizontal: 26, vertical: 24),
        constraints: const BoxConstraints(maxWidth: 344),
        child: LunaSurface.floatingPanel(
          dialog,
          rimIntensity: 0.60,
          padding: const EdgeInsets.fromLTRB(22, 20, 22, 16),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Text(
                '放弃未保存的修改？',
                style: TextStyle(
                  color: fg,
                  fontSize: 17.0,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const SizedBox(height: 8.0),
              Text(
                '返回后，本次修改不会保存。',
                style: TextStyle(
                  color: isStandard
                      ? scheme.onSurfaceVariant
                      : fg.withValues(alpha: 0.74),
                  fontSize: 14.0,
                  height: 1.45,
                ),
              ),
              const SizedBox(height: 18.0),
              Wrap(
                alignment: WrapAlignment.end,
                spacing: 8.0,
                runSpacing: 6.0,
                children: <Widget>[
                  LunaDialogPillButton(
                    label: '继续编辑',
                    fill: LunaSurface.fieldFillOf(dialog, glassAlpha: 0.11),
                    foreground: fg,
                    onPressed: () => Navigator.pop(dialog, false),
                  ),
                  LunaDialogPillButton(
                    label: '放弃修改',
                    fill: isStandard
                        ? scheme.errorContainer
                        : const Color(0x50C96873),
                    foreground: isStandard ? scheme.onErrorContainer : fg,
                    onPressed: () => Navigator.pop(dialog, true),
                  ),
                ],
              ),
            ],
          ),
        ),
      );
    },
  );
  return discard == true;
}
