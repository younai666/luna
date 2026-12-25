import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/screens/customize_screen.dart';
import 'package:luna/screens/luna_character_card_transfer.dart';
import 'package:luna/screens/persona/persona_identity_card.dart';
import 'package:luna/screens/persona/persona_quick_writer_dialog.dart';
import 'package:luna/screens/persona/persona_section_card.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

part 'persona_ai_writer.dart';

class PersonaScreen extends StatefulWidget {
  const PersonaScreen({super.key, this.cardId, this.isCreating = false});
  final String? cardId;
  final bool isCreating;

  static const Key screenKey = Key('luna_persona_screen');
  static const Key backButtonKey = Key('luna_persona_back');
  static const Key exportButtonKey = Key('luna_persona_export');
  static const Key saveButtonKey = Key('luna_persona_save');
  static const Key confirmCreateButtonKey = Key('luna_persona_confirm_create');
  static const Key avatarPickKey = PersonaIdentityCard.avatarPickKey;
  static const Key avatarClearKey = PersonaIdentityCard.avatarClearKey;
  static const Key avatarTitleKey = PersonaIdentityCard.avatarTitleKey;
  static const Key nameFieldKey = PersonaIdentityCard.nameFieldKey;
  static const Key remarkNameFieldKey = PersonaIdentityCard.remarkNameFieldKey;
  static const Key descriptionFieldKey = PersonaIdentityCard.descriptionFieldKey;
  static const Key quickWriterButtonKey = Key('luna_persona_quick_writer_btn');
  static const Key quickWriterDialogKey = PersonaQuickWriterDialog.dialogKey;
  static const Key quickWriterHintFieldKey = PersonaQuickWriterDialog.hintFieldKey;
  static const Key quickWriterGenerateButtonKey = PersonaQuickWriterDialog.generateButtonKey;
  static const Key quickWriterApplyButtonKey = PersonaQuickWriterDialog.applyButtonKey;
  static const Key quickWriterConfigureModelKey = PersonaQuickWriterDialog.configureModelKey;
  static const Key promptFieldKey = Key('luna_persona_prompt');
  static const Key relationshipFieldKey = Key('luna_persona_relationship');
  static const Key sceneFieldKey = Key('luna_persona_scene');
  static const Key aiSceneButtonKey = Key('luna_persona_ai_scene_btn');
  static const Key aiSceneDialogKey = Key('luna_persona_ai_scene_dialog');
  static const Key aiSceneHintFieldKey = Key('luna_persona_ai_scene_hint');
  static const Key aiSceneGenerateButtonKey = Key('luna_persona_ai_scene_generate');
  static const Key aiScenePreviewFieldKey = Key('luna_persona_ai_scene_preview');
  static const Key aiSceneApplyButtonKey = Key('luna_persona_ai_scene_apply');
  static const Key aiPersonaButtonKey = Key('luna_persona_ai_persona_btn');
  static const Key aiPersonaDialogKey = Key('luna_persona_ai_persona_dialog');
  static const Key chatStyleFieldKey = Key('luna_persona_chat_style');
  static const Key advancedSectionToggleKey = Key('luna_persona_advanced_toggle');
  static const Key advancedPromptFieldKey = Key('luna_persona_advanced');
  static const Key marksFieldKey = Key('luna_persona_marks');

  @override
  State<PersonaScreen> createState() => _PersonaScreenState();
}

class _PersonaScreenState extends State<PersonaScreen> {
  final _scrollController = ScrollController();
  late final PersonaDraftControllers _draft;
  late final String _editingCardId, _defaultDraftName;
  late String _savedDigest;
  String _avatarPath = '', _savedAvatarPath = '';
  String? _committingAvatarPath;
  bool _advancedExpanded = false, _isDirty = false, _isSaving = false;
  bool _isPickingAvatar = false, _confirmingDiscard = false;

  @override
  void initState() {
    super.initState();
    _defaultDraftName = '新角色 ${LunaRustBridge.personaLibrary.value.cards.length + 1}';
    _editingCardId = widget.isCreating
        ? 'draft_${DateTime.now().microsecondsSinceEpoch}'
        : (widget.cardId ?? LunaRustBridge.activeCharacterCard.id);
    final active = widget.isCreating ? null : LunaRustBridge.characterCard(_editingCardId);
    _avatarPath = _savedAvatarPath = active?.avatarPath ?? '';
    _draft = PersonaDraftControllers(
      active: active,
      scene: widget.isCreating ? '' : LunaRustBridge.sceneForCard(_editingCardId),
    );
    _advancedExpanded = _draft.hasAdvancedContent;
    _savedDigest = _draft.digest(_avatarPath);
    for (final c in _draft.all) {
      c.addListener(_syncDirty);
    }
  }

  @override
  void dispose() {
    dismissLunaToast();
    if (_avatarPath.isNotEmpty &&
        _avatarPath != _savedAvatarPath &&
        _avatarPath != _committingAvatarPath) {
      unawaited(LunaChatStorage.deleteCharacterAvatar(_avatarPath));
    }
    _scrollController.dispose();
    for (final c in _draft.all) {
      c.removeListener(_syncDirty);
    }
    _draft.dispose();
    super.dispose();
  }

  String get _effectiveName =>
      _draft.name.text.trim().isNotEmpty ? _draft.name.text.trim() : _defaultDraftName;

  void _syncDirty() {
    final next = _draft.digest(_avatarPath) != _savedDigest;
    if (next != _isDirty && mounted) setState(() => _isDirty = next);
  }

  void _loadCard(CharacterCardDto card) {
    _avatarPath = _savedAvatarPath = card.avatarPath;
    _draft.load(card, LunaRustBridge.sceneForCard(card.id));
    if (_draft.hasAdvancedContent) _advancedExpanded = true;
    _savedDigest = _draft.digest(_avatarPath);
    _isDirty = false;
  }

  Future<void> _pickAvatar() async {
    if (_isPickingAvatar || _isSaving) return;
    setState(() => _isPickingAvatar = true);
    try {
      final path = await pickAndPersistPersonaAvatar(
        cardId: _editingCardId,
        currentPath: _avatarPath,
        savedPath: _savedAvatarPath,
        isMounted: () => mounted,
      );
      if (path == null || !mounted) return;
      setState(() => _avatarPath = path);
      await _applyAvatarChange(path);
    } catch (_) {
      if (mounted) showLunaToast(context, '无法更换头像', isError: true);
    } finally {
      if (mounted) setState(() => _isPickingAvatar = false);
    }
  }

  Future<void> _clearAvatar() async {
    if (_isPickingAvatar || _isSaving || _avatarPath.isEmpty) return;
    HapticFeedback.selectionClick();
    setState(() => _isPickingAvatar = true);
    final prev = _avatarPath;
    final prevSaved = _savedAvatarPath;
    try {
      setState(() => _avatarPath = '');
      if (prev != prevSaved) {
        unawaited(LunaChatStorage.deleteCharacterAvatar(prev));
      }
      await _applyAvatarChange('');
    } finally {
      if (mounted) setState(() => _isPickingAvatar = false);
    }
  }

  Future<void> _applyAvatarChange(String nextAvatar) async {
    if (widget.isCreating) return _syncDirty();
    final previousSaved = _savedAvatarPath;
    _committingAvatarPath = nextAvatar.isEmpty ? null : nextAvatar;
    try {
      final ok = await savePersonaAvatarOnly(
        cardId: _editingCardId,
        previousSavedPath: previousSaved,
        nextAvatarPath: nextAvatar,
      );
      if (!ok) {
        if (nextAvatar.isNotEmpty && nextAvatar != previousSaved) {
          unawaited(LunaChatStorage.deleteCharacterAvatar(nextAvatar));
        }
        if (mounted) {
          setState(() => _avatarPath = previousSaved);
          _syncDirty();
          showLunaToast(context, '头像更新失败', isError: true);
        }
        return;
      }
      _savedAvatarPath = nextAvatar;
      _savedDigest = [..._savedDigest.split('\u0000').take(9), nextAvatar].join('\u0000');
      _syncDirty();
      if (mounted) showLunaToast(context, nextAvatar.isEmpty ? '已清除头像' : '已更新头像');
    } catch (_) {
      if (nextAvatar.isNotEmpty && nextAvatar != previousSaved) {
        unawaited(LunaChatStorage.deleteCharacterAvatar(nextAvatar));
      }
      if (mounted) {
        setState(() => _avatarPath = previousSaved);
        _syncDirty();
        showLunaToast(context, '头像更新失败', isError: true);
      }
    } finally {
      if (_committingAvatarPath == nextAvatar) {
        _committingAvatarPath = null;
      }
    }
  }

  Future<void> _handleSave() async {
    if (_isSaving) return;
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    final existing = widget.isCreating ? null : LunaRustBridge.characterCard(_editingCardId);
    if (!widget.isCreating && existing == null) return;
    setState(() => _isSaving = true);
    final prevSavedAvatar = _savedAvatarPath;
    try {
      await LunaRustBridge.saveCharacterCardEntry(
        _draft.toCard(
          id: widget.isCreating ? '' : _editingCardId,
          resolvedName: widget.isCreating ? _effectiveName : _draft.name.text,
          openingStatement: existing?.openingStatement ?? '',
          avatarPath: _avatarPath,
          isDefault: existing?.isDefault ?? false,
        ),
        setActive: false,
        existingOnly: !widget.isCreating,
      );
      _savedAvatarPath = _avatarPath;
      if (widget.isCreating) {
        _savedDigest = _draft.digest(_avatarPath);
        _isDirty = false;
        if (mounted) Navigator.of(context).pop(true);
        return;
      }
      if (prevSavedAvatar.isNotEmpty && prevSavedAvatar != _avatarPath) {
        unawaited(LunaChatStorage.deleteCharacterAvatar(prevSavedAvatar));
      }
      if (mounted) {
        final updated = LunaRustBridge.characterCard(_editingCardId);
        if (updated != null) setState(() => _loadCard(updated));
        showLunaToast(context, '已保存角色卡');
      }
    } catch (error) {
      if (mounted) showLunaToast(context, '$error', isError: true);
    } finally {
      if (mounted) setState(() => _isSaving = false);
    }
  }

  Future<void> _exportCard() async {
    if (_isSaving) return;
    if (_isDirty) return showLunaToast(context, '请先保存修改后再导出');
    final card = LunaRustBridge.characterCard(_editingCardId);
    if (card == null) return;
    HapticFeedback.selectionClick();
    await LunaCharacterCardTransfer.exportSingle(context, card);
  }

  Future<void> _confirmDiscard() async {
    if (_confirmingDiscard || _isSaving || _isPickingAvatar) return;
    _confirmingDiscard = true;
    final discard = await showPersonaDiscardDialog(context);
    _confirmingDiscard = false;
    if (discard && mounted) Navigator.of(context).pop();
  }

  Future<void> _openQuickWriter(BuildContext anchor) async {
    if (_isSaving) return;
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    final draft = await showLunaGlassPopup<PersonaQuickDraftValues>(
      anchor,
      builder: (_) => PersonaQuickWriterDialog(
        cardId: widget.isCreating ? null : _editingCardId,
        name: _effectiveName,
      ),
    );
    if (!mounted || draft == null) return;
    _draft.applyQuickDraft(
      descriptionText: draft.description,
      settingText: draft.characterSetting,
      relationshipText: draft.relationshipBaseline,
      sceneText: draft.scene,
      styleText: draft.chatStyle,
    );
    showLunaToast(context, '已填入角色草稿，记得保存');
  }

  Future<void> _openAiWriter(BuildContext anchor, _AiWriterTarget target) async {
    if (_isSaving) return;
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    final result = await showLunaGlassPopup<String>(
      anchor,
      builder: (_) => _AiDraftWriterDialog(
        target: target,
        cardId: widget.isCreating ? null : _editingCardId,
        name: _effectiveName,
        description: _draft.description.text.trim(),
        characterSetting: _draft.setting.text.trim(),
        relationshipBaseline: _draft.relationship.text.trim(),
        chatStyle: _draft.chatStyle.text.trim(),
        currentScene: _draft.scene.text.trim(),
      ),
    );
    if (!mounted || result == null) return;
    (target == _AiWriterTarget.scene ? _draft.scene : _draft.setting).text = result;
    showLunaToast(context, target == _AiWriterTarget.scene ? '已填入场景草稿，记得右上角保存' : '已填入核心人设');
  }

  @override
  Widget build(BuildContext context) => PopScope<Object?>(
    canPop: !_isDirty && !_isSaving && !_isPickingAvatar,
    onPopInvokedWithResult: (didPop, _) {
      if (!didPop) unawaited(_confirmDiscard());
    },
    child: LunaSettingsPage(
      adaptiveGlass: true,
      screenKey: PersonaScreen.screenKey,
      controller: _scrollController,
      bottomPadding: 36.0,
      onBackgroundTap: () => FocusManager.instance.primaryFocus?.unfocus(),
      header: LunaGlassPageHeader(
        title: widget.isCreating ? '添加角色' : '人设',
        backButtonKey: PersonaScreen.backButtonKey,
        backRimAngleRad: -0.30,
        trailingWidth: widget.isCreating ? 46 : 98,
        onBack: () => Navigator.of(context).maybePop(),
        trailing: PersonaHeaderTrailing(
          isCreating: widget.isCreating,
          exportButtonKey: PersonaScreen.exportButtonKey,
          saveButtonKey: PersonaScreen.saveButtonKey,
          onExport: _exportCard,
          onSave: _handleSave,
        ),
      ),
      buildChildren: (context) => [
        PersonaFormCards(
          controllers: _draft,
          identityCard: PersonaIdentityCard(
            cardId: _editingCardId,
            isCreating: widget.isCreating,
            defaultDraftName: _defaultDraftName,
            avatarPath: _avatarPath,
            isPickingAvatar: _isPickingAvatar,
            namePreviewListenable: _draft.namePreview,
            nameController: _draft.name,
            remarkNameController: _draft.remark,
            descriptionController: _draft.description,
            onPickAvatar: _pickAvatar,
            onClearAvatar: _clearAvatar,
          ),
          quickBanner: PersonaQuickDraftBanner(
            buttonKey: PersonaScreen.quickWriterButtonKey,
            prominent: widget.isCreating || _draft.isPersonaBlank,
            onPressed: () => _openQuickWriter(context),
          ),
          quickBannerProminent: widget.isCreating || _draft.isPersonaBlank,
          promptFieldKey: PersonaScreen.promptFieldKey,
          relationshipFieldKey: PersonaScreen.relationshipFieldKey,
          sceneFieldKey: PersonaScreen.sceneFieldKey,
          chatStyleFieldKey: PersonaScreen.chatStyleFieldKey,
          aiPersonaButtonKey: PersonaScreen.aiPersonaButtonKey,
          aiSceneButtonKey: PersonaScreen.aiSceneButtonKey,
          advancedToggleKey: PersonaScreen.advancedSectionToggleKey,
          advancedFieldKey: PersonaScreen.advancedPromptFieldKey,
          marksFieldKey: PersonaScreen.marksFieldKey,
          confirmCreateKey: PersonaScreen.confirmCreateButtonKey,
          advancedExpanded: _advancedExpanded,
          isCreating: widget.isCreating,
          isSaving: _isSaving,
          onAiPersona: () => _openAiWriter(context, _AiWriterTarget.persona),
          onAiScene: () => _openAiWriter(context, _AiWriterTarget.scene),
          onToggleAdvanced: () {
            HapticFeedback.selectionClick();
            setState(() => _advancedExpanded = !_advancedExpanded);
          },
          onConfirmCreate: _handleSave,
        ),
      ],
    ),
  );
}
