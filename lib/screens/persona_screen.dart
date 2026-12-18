import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

part 'persona_ai_writer.dart';

class PersonaScreen extends StatefulWidget {
  const PersonaScreen({super.key, this.cardId, this.isCreating = false});

  final String? cardId;
  final bool isCreating;

  static const Key screenKey = Key('luna_persona_screen');
  static const Key backButtonKey = Key('luna_persona_back');
  static const Key saveButtonKey = Key('luna_persona_save');
  static const Key confirmCreateButtonKey = Key('luna_persona_confirm_create');
  static const Key avatarPickKey = Key('luna_persona_avatar_pick');
  static const Key avatarClearKey = Key('luna_persona_avatar_clear');
  static const Key avatarTitleKey = Key('luna_persona_avatar_title');
  static const Key nameFieldKey = Key('luna_persona_name');
  static const Key remarkNameFieldKey = Key('luna_persona_remark_name');
  static const Key descriptionFieldKey = Key('luna_persona_description');
  static const Key promptFieldKey = Key('luna_persona_prompt');
  static const Key sceneFieldKey = Key('luna_persona_scene');
  static const Key aiSceneButtonKey = Key('luna_persona_ai_scene_btn');
  static const Key aiSceneDialogKey = Key('luna_persona_ai_scene_dialog');
  static const Key aiSceneHintFieldKey = Key('luna_persona_ai_scene_hint');
  static const Key aiSceneGenerateButtonKey = Key(
    'luna_persona_ai_scene_generate',
  );
  static const Key aiScenePreviewFieldKey = Key(
    'luna_persona_ai_scene_preview',
  );
  static const Key aiSceneApplyButtonKey = Key('luna_persona_ai_scene_apply');
  static const Key aiPersonaButtonKey = Key('luna_persona_ai_persona_btn');
  static const Key aiPersonaDialogKey = Key('luna_persona_ai_persona_dialog');
  static const Key chatStyleFieldKey = Key('luna_persona_chat_style');
  static const Key advancedPromptFieldKey = Key('luna_persona_advanced');
  static const Key marksFieldKey = Key('luna_persona_marks');

  @override
  State<PersonaScreen> createState() => _PersonaScreenState();
}

class _PersonaScreenState extends State<PersonaScreen> {
  final ScrollController _scrollController = ScrollController();
  late final TextEditingController _nameController;
  late final TextEditingController _remarkNameController;
  late final TextEditingController _descriptionController;
  late final TextEditingController _settingController;
  late final TextEditingController _sceneController;
  late final TextEditingController _chatStyleController;
  late final TextEditingController _advancedController;
  late final TextEditingController _marksController;
  late final Listenable _namePreviewListenable;

  late final String _editingCardId;
  late final String _defaultDraftName;
  String _avatarPath = '';
  String _savedAvatarPath = '';
  bool _isSaving = false;
  bool _isPickingAvatar = false;

  @override
  void initState() {
    super.initState();
    _defaultDraftName =
        '新角色 ${LunaRustBridge.personaLibrary.value.cards.length + 1}';
    if (widget.isCreating) {
      _editingCardId = 'draft_${DateTime.now().microsecondsSinceEpoch}';
      _avatarPath = '';
      _savedAvatarPath = '';
      _nameController = TextEditingController();
      _remarkNameController = TextEditingController();
      _descriptionController = TextEditingController();
      _settingController = TextEditingController();
      _sceneController = TextEditingController();
      _chatStyleController = TextEditingController();
      _advancedController = TextEditingController();
      _marksController = TextEditingController();
    } else {
      _editingCardId = widget.cardId ?? LunaRustBridge.activeCharacterCard.id;
      final active = LunaRustBridge.characterCard(_editingCardId);
      _avatarPath = active?.avatarPath ?? '';
      _savedAvatarPath = _avatarPath;
      _nameController = TextEditingController(text: active?.name);
      _remarkNameController = TextEditingController(text: active?.remarkName);
      _descriptionController = TextEditingController(text: active?.description);
      _settingController = TextEditingController(
        text: active?.characterSetting,
      );
      _sceneController = TextEditingController(
        text: LunaRustBridge.sceneForCard(_editingCardId),
      );
      _chatStyleController = TextEditingController(text: active?.chatStyle);
      _advancedController = TextEditingController(text: active?.advancedPrompt);
      _marksController = TextEditingController(text: active?.marks);
    }
    _namePreviewListenable = Listenable.merge(<Listenable>[
      _nameController,
      _remarkNameController,
    ]);
  }

  @override
  void dispose() {
    dismissLunaToast();
    if (_avatarPath.isNotEmpty && _avatarPath != _savedAvatarPath) {
      unawaited(LunaChatStorage.deleteCharacterAvatar(_avatarPath));
    }
    _scrollController.dispose();
    _nameController.dispose();
    _remarkNameController.dispose();
    _descriptionController.dispose();
    _settingController.dispose();
    _sceneController.dispose();
    _chatStyleController.dispose();
    _advancedController.dispose();
    _marksController.dispose();
    super.dispose();
  }

  void _loadCardIntoControllers(CharacterCardDto card) {
    _avatarPath = card.avatarPath;
    _savedAvatarPath = card.avatarPath;
    _nameController.text = card.name;
    _remarkNameController.text = card.remarkName;
    _descriptionController.text = card.description;
    _settingController.text = card.characterSetting;
    _sceneController.text = LunaRustBridge.sceneForCard(card.id);
    _chatStyleController.text = card.chatStyle;
    _advancedController.text = card.advancedPrompt;
    _marksController.text = card.marks;
  }

  Future<void> _pickAvatar() async {
    if (_isPickingAvatar || _isSaving) return;
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    setState(() => _isPickingAvatar = true);
    try {
      final picked = await LunaPhotoPicker.pickPhoto();
      if (picked == null || !mounted) return;
      final persisted = await LunaChatStorage.persistCharacterAvatar(
        cardId: _editingCardId,
        sourcePath: picked.path,
      );
      if (!mounted) {
        if (persisted != _savedAvatarPath) {
          unawaited(LunaChatStorage.deleteCharacterAvatar(persisted));
        }
        return;
      }
      final previousDraft = _avatarPath;
      setState(() => _avatarPath = persisted);
      if (previousDraft.isNotEmpty &&
          previousDraft != _savedAvatarPath &&
          previousDraft != persisted) {
        unawaited(LunaChatStorage.deleteCharacterAvatar(previousDraft));
      }
      if (!widget.isCreating) {
        await _persistAvatarOnly(persisted);
      }
    } catch (_) {
      if (mounted) showLunaToast(context, '无法更换头像', isError: true);
    } finally {
      if (mounted) setState(() => _isPickingAvatar = false);
    }
  }

  Future<void> _clearAvatar() async {
    if (_isSaving || _avatarPath.isEmpty) return;
    HapticFeedback.selectionClick();
    final oldDraft = _avatarPath;
    setState(() => _avatarPath = '');
    if (oldDraft != _savedAvatarPath) {
      unawaited(LunaChatStorage.deleteCharacterAvatar(oldDraft));
    }
    if (!widget.isCreating) {
      await _persistAvatarOnly('');
    }
  }

  Future<void> _persistAvatarOnly(String nextAvatarPath) async {
    final card = LunaRustBridge.characterCard(_editingCardId);
    if (card == null) return;
    final previousSaved = _savedAvatarPath;
    try {
      await LunaRustBridge.saveCharacterCardEntry(
        CharacterCardDto(
          id: card.id,
          name: card.name,
          remarkName: card.remarkName,
          description: card.description,
          characterSetting: card.characterSetting,
          openingStatement: card.openingStatement,
          chatStyle: card.chatStyle,
          advancedPrompt: card.advancedPrompt,
          marks: card.marks,
          avatarPath: nextAvatarPath,
          isDefault: card.isDefault,
          scene: card.scene,
        ),
        setActive: false,
        existingOnly: true,
      );
      _savedAvatarPath = nextAvatarPath;
      if (previousSaved.isNotEmpty && previousSaved != nextAvatarPath) {
        unawaited(LunaChatStorage.deleteCharacterAvatar(previousSaved));
      }
      if (mounted) {
        showLunaToast(context, nextAvatarPath.isEmpty ? '已清除头像' : '已更新头像');
      }
    } catch (_) {
      if (mounted) {
        showLunaToast(context, '头像更新失败', isError: true);
      }
    }
  }

  Future<void> _handleSave() async {
    if (_isSaving) return;
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();

    if (widget.isCreating) {
      setState(() => _isSaving = true);
      try {
        final String resolvedName = _nameController.text.trim().isNotEmpty
            ? _nameController.text.trim()
            : _defaultDraftName;
        await LunaRustBridge.saveCharacterCardEntry(
          CharacterCardDto(
            id: '',
            name: resolvedName,
            remarkName: _remarkNameController.text,
            description: _descriptionController.text,
            characterSetting: _settingController.text,
            openingStatement: '',
            chatStyle: _chatStyleController.text,
            advancedPrompt: _advancedController.text,
            marks: _marksController.text,
            avatarPath: _avatarPath,
            isDefault: false,
            scene: _sceneController.text,
          ),
          setActive: false,
          existingOnly: false,
        );
        _savedAvatarPath = _avatarPath;
        if (mounted) {
          Navigator.of(context).pop(true);
        }
      } catch (error) {
        if (mounted) {
          showLunaToast(context, '$error', isError: true);
        }
      } finally {
        if (mounted) {
          setState(() => _isSaving = false);
        }
      }
      return;
    }

    final card = LunaRustBridge.characterCard(_editingCardId);
    if (card == null) return;
    setState(() => _isSaving = true);
    final previousSavedAvatar = _savedAvatarPath;
    try {
      await LunaRustBridge.saveCharacterCardEntry(
        CharacterCardDto(
          id: _editingCardId,
          name: _nameController.text,
          remarkName: _remarkNameController.text,
          description: _descriptionController.text,
          characterSetting: _settingController.text,
          openingStatement: card.openingStatement,
          chatStyle: _chatStyleController.text,
          advancedPrompt: _advancedController.text,
          marks: _marksController.text,
          avatarPath: _avatarPath,
          isDefault: card.isDefault,
          scene: _sceneController.text,
        ),
        setActive: false,
        existingOnly: true,
      );
      if (previousSavedAvatar.isNotEmpty &&
          previousSavedAvatar != _avatarPath) {
        unawaited(LunaChatStorage.deleteCharacterAvatar(previousSavedAvatar));
      }
      if (mounted) {
        final updated = LunaRustBridge.characterCard(_editingCardId);
        if (updated != null) {
          setState(() => _loadCardIntoControllers(updated));
        }
        showLunaToast(context, '已保存角色卡');
      }
    } catch (error) {
      if (mounted) {
        showLunaToast(context, '$error', isError: true);
      }
    } finally {
      if (mounted) {
        setState(() => _isSaving = false);
      }
    }
  }

  Widget _buildAvatarCard(BuildContext context) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color pickFill = isStandard
        ? scheme.primaryContainer
        : foreground.withValues(alpha: 0.11);
    final Color pickInk = isStandard ? scheme.onPrimaryContainer : foreground;
    final Color clearInk = isStandard
        ? scheme.onSurfaceVariant
        : foreground.withAlpha(0xB8);
    return AnimatedBuilder(
      animation: _namePreviewListenable,
      builder: (context, _) {
        final String typedName = _nameController.text.trim();
        final String typedRemark = _remarkNameController.text.trim();
        final String liveName = typedName.isNotEmpty
            ? typedName
            : (typedRemark.isNotEmpty
                  ? typedRemark
                  : (widget.isCreating ? _defaultDraftName : 'Luna'));
        return LunaSurface(
          borderRadius: prism.AppCorner.xl,
          rimIntensity: 0.60,
          frostStrength: 0.38,
          rimAngleRad: -0.22,
          padding: const EdgeInsets.fromLTRB(18.0, 14.0, 14.0, 14.0),
          child: Row(
            children: <Widget>[
              GestureDetector(
                onTap: _pickAvatar,
                child: LunaCharacterAvatar(
                  cardId: _editingCardId,
                  displayName: liveName,
                  avatarPath: _avatarPath,
                  size: 56.0,
                ),
              ),
              const SizedBox(width: 14.0),
              Expanded(
                child: Text(
                  liveName,
                  key: PersonaScreen.avatarTitleKey,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: foreground,
                    fontSize: 16.5,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              const SizedBox(width: 8.0),
              if (_avatarPath.isNotEmpty) ...[
                prism.PressSurface(
                  key: PersonaScreen.avatarClearKey,
                  fill: const Color(0x00000000),
                  shape: prism.AppShape.full,
                  inkColor: clearInk,
                  inert: _isPickingAvatar,
                  showsHover: !_isPickingAvatar,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 10.0,
                    vertical: 8.0,
                  ),
                  onPressed: _isPickingAvatar ? null : _clearAvatar,
                  child: Text(
                    '清除',
                    style: TextStyle(
                      color: clearInk,
                      fontSize: 13.5,
                      fontWeight: FontWeight.w500,
                    ),
                  ),
                ),
                const SizedBox(width: 4.0),
              ],
              prism.PressSurface(
                key: PersonaScreen.avatarPickKey,
                fill: pickFill,
                shape: prism.AppShape.full,
                inert: _isPickingAvatar,
                showsHover: !_isPickingAvatar,
                padding: const EdgeInsets.symmetric(
                  horizontal: 13.0,
                  vertical: 8.0,
                ),
                onPressed: _isPickingAvatar ? null : _pickAvatar,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    LunaGlyph.camera(size: 15.5, color: pickInk),
                    const SizedBox(width: 6.0),
                    Text(
                      _avatarPath.isEmpty ? '设置' : '更换',
                      style: TextStyle(
                        color: pickInk,
                        fontSize: 13.5,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        );
      },
    );
  }

  Widget _singleLineFieldRow(
    BuildContext context, {
    required Key fieldKey,
    required Widget icon,
    required String label,
    required TextEditingController controller,
    required String hint,
    double fontSize = 14.5,
  }) {
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(18.0, 13.0, 18.0, 13.0),
      child: Row(
        children: <Widget>[
          SizedBox(width: 22.0, child: Center(child: icon)),
          const SizedBox(width: 12.0),
          Text(
            label,
            style: TextStyle(
              color: foreground,
              fontSize: 15.0,
              fontWeight: FontWeight.w600,
            ),
          ),
          const SizedBox(width: 14.0),
          Expanded(
            child: TextField(
              contextMenuBuilder: buildLunaTextMenu,
              key: fieldKey,
              controller: controller,
              textAlign: TextAlign.end,
              style: TextStyle(color: foreground, fontSize: fontSize),
              decoration: InputDecoration(
                isDense: true,
                border: InputBorder.none,
                contentPadding: const EdgeInsets.symmetric(vertical: 4.0),
                hintText: hint,
                hintStyle: TextStyle(
                  color: foreground.withAlpha(0xA8),
                  fontSize: fontSize - 0.5,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Future<void> _openAiWriter(
    BuildContext anchor,
    _AiWriterTarget target,
  ) async {
    if (_isSaving) return;
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    final String? result = await showLunaGlassPopup<String>(
      anchor,
      builder: (_) => _AiDraftWriterDialog(
        target: target,
        cardId: widget.isCreating ? null : _editingCardId,
        name: _nameController.text.trim().isNotEmpty
            ? _nameController.text.trim()
            : _defaultDraftName,
        description: _descriptionController.text.trim(),
        characterSetting: _settingController.text.trim(),
        chatStyle: _chatStyleController.text.trim(),
        currentScene: _sceneController.text.trim(),
      ),
    );
    if (!mounted || result == null) return;
    final controller = target == _AiWriterTarget.scene
        ? _sceneController
        : _settingController;
    controller.text = result;
    showLunaToast(
      context,
      target == _AiWriterTarget.scene ? '已填入场景草稿，记得右上角保存' : '已填入核心人设',
    );
  }

  Widget _aiWriterButton(BuildContext context, _AiWriterTarget target) {
    final bool isStandard =
        LunaThemeScope.surfaceStyleOf(context) == LunaSurfaceStyle.standard;
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final foreground = LunaBackdropStyle.glassForegroundOf(context);
    final accent = isStandard
        ? scheme.primary
        : Theme.of(context).colorScheme.primary;
    final isLight =
        LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light;
    final Color fill = isStandard
        ? scheme.primaryContainer
        : foreground.withValues(alpha: isLight ? 0.09 : 0.13);
    final Color textColor = isStandard ? scheme.onPrimaryContainer : foreground;
    final Color starColor = isStandard ? scheme.onPrimaryContainer : accent;
    return prism.PressSurface(
      key: target.controlKey('btn'),
      fill: fill,
      shape: prism.AppShape.full,
      padding: const EdgeInsets.symmetric(horizontal: 11.5, vertical: 6.0),
      onPressed: () => _openAiWriter(context, target),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          LunaGlyph.sparkleStar(size: 14.0, color: starColor, filled: true),
          const SizedBox(width: 5.0),
          Text(
            target.buttonLabel,
            style: TextStyle(
              color: textColor,
              fontSize: 12.5,
              fontWeight: FontWeight.w600,
            ),
          ),
        ],
      ),
    );
  }

  Widget _multilineSection(
    BuildContext context, {
    required Key fieldKey,
    required Widget icon,
    required String title,
    String? badge,
    Widget? trailing,
    required TextEditingController controller,
    required String hint,
    required int minLines,
    required int maxLines,
    EdgeInsetsGeometry padding = const EdgeInsets.fromLTRB(18, 16, 18, 16),
  }) {
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    return Padding(
      padding: padding,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Row(
            children: <Widget>[
              SizedBox(width: 22.0, child: Center(child: icon)),
              const SizedBox(width: 11.0),
              Text(
                title,
                style: TextStyle(
                  color: foreground,
                  fontSize: 15.0,
                  fontWeight: FontWeight.w600,
                ),
              ),
              if (badge != null) ...[
                const SizedBox(width: 7.0),
                Text(
                  badge,
                  style: TextStyle(
                    color: foreground.withAlpha(0x88),
                    fontSize: 12.0,
                    fontWeight: FontWeight.w500,
                  ),
                ),
              ],
              if (trailing != null) ...[const Spacer(), trailing],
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
            style: TextStyle(color: foreground, fontSize: 14.0, height: 1.5),
            decoration: InputDecoration(
              isDense: true,
              border: InputBorder.none,
              contentPadding: EdgeInsets.zero,
              hintText: hint,
              hintStyle: TextStyle(
                color: foreground.withAlpha(0xA8),
                fontSize: 13.6,
              ),
            ),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return LunaSettingsPage(
      adaptiveGlass: true,
      screenKey: PersonaScreen.screenKey,
      controller: _scrollController,
      bottomPadding: 36.0,
      onBackgroundTap: () => FocusManager.instance.primaryFocus?.unfocus(),
      header: LunaGlassPageHeader(
        title: widget.isCreating ? '添加角色' : '人设',
        backButtonKey: PersonaScreen.backButtonKey,
        backRimAngleRad: -0.30,
        onBack: () => Navigator.of(context).maybePop(),
        trailing: lunaSettingsSaveButton(
          key: PersonaScreen.saveButtonKey,
          semanticsLabel: widget.isCreating ? '确认添加角色' : '保存角色卡',
          onTap: _handleSave,
        ),
      ),
      buildChildren: (context) {
        final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
        return [
          Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              // Top Card: Circular Avatar Picker & Real-time Name Preview
              _buildAvatarCard(context),

              const SizedBox(height: 16.0),

              // Card 1: 角色名称 / 备注名称 / 角色简介
              LunaSurface(
                borderRadius: prism.AppCorner.xl,
                rimIntensity: 0.60,
                frostStrength: 0.38,
                rimAngleRad: -0.40,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    _singleLineFieldRow(
                      context,
                      fieldKey: PersonaScreen.nameFieldKey,
                      icon: LunaGlyph.persona(color: foreground, size: 19.5),
                      label: '角色名称',
                      controller: _nameController,
                      hint: widget.isCreating ? _defaultDraftName : 'Luna',
                    ),
                    const LunaGlassCardDivider(),
                    _singleLineFieldRow(
                      context,
                      fieldKey: PersonaScreen.remarkNameFieldKey,
                      icon: LunaGlyph.sparkleStar(
                        color: foreground,
                        size: 18.5,
                      ),
                      label: '备注名称',
                      controller: _remarkNameController,
                      hint: '留空则显示角色名称…',
                    ),
                    const LunaGlassCardDivider(),
                    _singleLineFieldRow(
                      context,
                      fieldKey: PersonaScreen.descriptionFieldKey,
                      icon: LunaGlyph.info(color: foreground, size: 18.5),
                      label: '角色简介',
                      controller: _descriptionController,
                      hint: '一句话概括角色定位…',
                      fontSize: 14.0,
                    ),
                  ],
                ),
              ),

              const SizedBox(height: 16.0),

              // Card 2: 核心人设
              LunaSurface(
                borderRadius: prism.AppCorner.xl,
                rimIntensity: 0.60,
                frostStrength: 0.38,
                rimAngleRad: 0.64,
                child: _multilineSection(
                  context,
                  fieldKey: PersonaScreen.promptFieldKey,
                  icon: LunaGlyph.newChat(size: 18.5, color: foreground),
                  title: '核心人设',
                  trailing: _aiWriterButton(context, _AiWriterTarget.persona),
                  controller: _settingController,
                  hint: '身份、性格、背景故事、与你的关系…',
                  minLines: 5,
                  maxLines: 12,
                ),
              ),

              const SizedBox(height: 16.0),

              // Card 3: 场景（选填 + AI 帮写场景）
              LunaSurface(
                borderRadius: prism.AppCorner.xl,
                rimIntensity: 0.60,
                frostStrength: 0.38,
                rimAngleRad: -0.34,
                child: _multilineSection(
                  context,
                  fieldKey: PersonaScreen.sceneFieldKey,
                  icon: LunaGlyph.scene(size: 18.5, color: foreground),
                  title: '场景',
                  badge: '选填',
                  trailing: _aiWriterButton(context, _AiWriterTarget.scene),
                  controller: _sceneController,
                  hint: '居住地图、常去地点、工作日与周末弹性作息、共同生活设定（选填）…',
                  minLines: 3,
                  maxLines: 10,
                ),
              ),

              const SizedBox(height: 16.0),

              // Card 4: 对话风格与称呼
              LunaSurface(
                borderRadius: prism.AppCorner.xl,
                rimIntensity: 0.60,
                frostStrength: 0.38,
                rimAngleRad: -0.82,
                child: _multilineSection(
                  context,
                  fieldKey: PersonaScreen.chatStyleFieldKey,
                  icon: LunaGlyph.sparkleStar(size: 18.5, color: foreground),
                  title: '对话风格与称呼',
                  controller: _chatStyleController,
                  hint: '自称、对你的称呼、口癖、情绪节奏…',
                  minLines: 2,
                  maxLines: 6,
                ),
              ),

              const SizedBox(height: 16.0),

              // Card 5: 高级自定义指令 + 个人备注
              LunaSurface(
                borderRadius: prism.AppCorner.xl,
                rimIntensity: 0.60,
                frostStrength: 0.38,
                rimAngleRad: 0.94,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    _multilineSection(
                      context,
                      fieldKey: PersonaScreen.advancedPromptFieldKey,
                      icon: LunaGlyph.customize(color: foreground, size: 18.5),
                      title: '高级自定义指令',
                      controller: _advancedController,
                      hint: '扮演边界、禁止事项或额外系统引导词…',
                      minLines: 2,
                      maxLines: 6,
                      padding: const EdgeInsets.fromLTRB(18, 15, 18, 14),
                    ),
                    const LunaGlassCardDivider(),
                    _multilineSection(
                      context,
                      fieldKey: PersonaScreen.marksFieldKey,
                      icon: LunaGlyph.shield(color: foreground, size: 18.5),
                      title: '个人备注',
                      controller: _marksController,
                      hint: '仅本地记录，不会发给模型…',
                      minLines: 1,
                      maxLines: 4,
                      padding: const EdgeInsets.fromLTRB(18, 14, 18, 15),
                    ),
                  ],
                ),
              ),

              if (widget.isCreating) ...[
                const SizedBox(height: 18.0),
                Builder(
                  builder: (context) {
                    final bool isStandard =
                        LunaThemeScope.surfaceStyleOf(context) ==
                        LunaSurfaceStyle.standard;
                    final prism.ColorScheme scheme = prism.Theme.of(
                      context,
                    ).colorScheme;
                    final Color ctaInk = isStandard
                        ? scheme.onPrimary
                        : foreground;
                    return LunaSurface(
                      key: PersonaScreen.confirmCreateButtonKey,
                      borderRadius: prism.AppCorner.xl,
                      selected: isStandard,
                      fillsSelection: isStandard,
                      borderSide: isStandard ? BorderSide.none : null,
                      rimIntensity: 0.68,
                      frostStrength: 0.42,
                      rimAngleRad: -0.48,
                      onTap: _isSaving ? null : _handleSave,
                      padding: const EdgeInsets.symmetric(
                        horizontal: 18.0,
                        vertical: 15.0,
                      ),
                      child: SizedBox(
                        width: double.infinity,
                        child: Row(
                          mainAxisAlignment: MainAxisAlignment.center,
                          children: <Widget>[
                            LunaGlyph.check(size: 17.5, color: ctaInk),
                            const SizedBox(width: 8.0),
                            Text(
                              _isSaving ? '正在添加…' : '确认添加',
                              style: TextStyle(
                                color: ctaInk,
                                fontSize: 15.5,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                          ],
                        ),
                      ),
                    );
                  },
                ),
              ],
            ],
          ),
        ];
      },
    );
  }
}
