import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

/// Picks and persists an avatar file locally, cleaning up superseded drafts.
Future<String?> pickAndPersistPersonaAvatar({
  required String cardId,
  required String currentPath,
  required String savedPath,
  required bool Function() isMounted,
}) async {
  HapticFeedback.selectionClick();
  FocusManager.instance.primaryFocus?.unfocus();
  final picked = await LunaPhotoPicker.pickPhoto();
  if (picked == null || !isMounted()) return null;
  final persisted = await LunaChatStorage.persistCharacterAvatar(
    cardId: cardId,
    sourcePath: picked.path,
  );
  if (!isMounted()) {
    if (persisted != savedPath) {
      unawaited(LunaChatStorage.deleteCharacterAvatar(persisted));
    }
    return null;
  }
  if (currentPath.isNotEmpty &&
      currentPath != savedPath &&
      currentPath != persisted) {
    unawaited(LunaChatStorage.deleteCharacterAvatar(currentPath));
  }
  return persisted;
}

/// Immediately updates only `avatarPath` on an already-saved character card.
Future<bool> savePersonaAvatarOnly({
  required String cardId,
  required String previousSavedPath,
  required String nextAvatarPath,
}) async {
  final card = LunaRustBridge.characterCard(cardId);
  if (card == null) return false;
  await LunaRustBridge.saveCharacterCardEntry(
    CharacterCardDto(
      id: card.id,
      name: card.name,
      remarkName: card.remarkName,
      description: card.description,
      characterSetting: card.characterSetting,
      relationshipBaseline: card.relationshipBaseline,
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
  if (previousSavedPath.isNotEmpty && previousSavedPath != nextAvatarPath) {
    unawaited(LunaChatStorage.deleteCharacterAvatar(previousSavedPath));
  }
  return true;
}

/// Top minimalist identity card uniting avatar picker, live display preview,
/// and core single-line identity fields (name, remark, one-line tagline).
class PersonaIdentityCard extends StatelessWidget {
  const PersonaIdentityCard({
    super.key,
    required this.cardId,
    required this.isCreating,
    required this.defaultDraftName,
    required this.avatarPath,
    required this.isPickingAvatar,
    required this.namePreviewListenable,
    required this.nameController,
    required this.remarkNameController,
    required this.descriptionController,
    required this.onPickAvatar,
    required this.onClearAvatar,
  });

  static const Key avatarPickKey = Key('luna_persona_avatar_pick');
  static const Key avatarClearKey = Key('luna_persona_avatar_clear');
  static const Key avatarTitleKey = Key('luna_persona_avatar_title');
  static const Key nameFieldKey = Key('luna_persona_name');
  static const Key remarkNameFieldKey = Key('luna_persona_remark_name');
  static const Key descriptionFieldKey = Key('luna_persona_description');

  final String cardId;
  final bool isCreating;
  final String defaultDraftName;
  final String avatarPath;
  final bool isPickingAvatar;
  final Listenable namePreviewListenable;
  final TextEditingController nameController;
  final TextEditingController remarkNameController;
  final TextEditingController descriptionController;
  final VoidCallback onPickAvatar;
  final VoidCallback onClearAvatar;

  @override
  Widget build(BuildContext context) {
    final bool isStandard = LunaSurface.isStandardOf(context);
    final prism.ColorScheme scheme = prism.Theme.of(context).colorScheme;
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color mutedInk = isStandard
        ? scheme.onSurfaceVariant
        : foreground.withAlpha(0xAA);
    final Color badgeFill = isStandard
        ? (scheme.brightness == Brightness.dark
              ? scheme.surfaceContainerHighest
              : scheme.surfaceContainerHigh)
        : (LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light
              ? const Color(0xEBF2EFEA)
              : const Color(0xEB222222));
    final Color badgeRing = isStandard
        ? LunaSurface.tonalFillOf(context)
        : (LunaBackdropStyle.glassToneOf(context) == LunaGlassTone.light
              ? Colors.white.withValues(alpha: 0.85)
              : const Color(0xFF141414));

    return LunaSurface(
      borderRadius: prism.AppCorner.xl,
      rimIntensity: 0.60,
      frostStrength: 0.38,
      rimAngleRad: -0.28,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Padding(
            padding: const EdgeInsets.fromLTRB(18.0, 16.0, 14.0, 15.0),
            child: AnimatedBuilder(
              animation: namePreviewListenable,
              builder: (context, _) {
                final String typedName = nameController.text.trim();
                final String typedRemark = remarkNameController.text.trim();
                final String liveName = typedName.isNotEmpty
                    ? typedName
                    : (typedRemark.isNotEmpty
                          ? typedRemark
                          : (isCreating ? defaultDraftName : 'Luna'));
                return Row(
                  children: <Widget>[
                    Semantics(
                      button: true,
                      enabled: !isPickingAvatar,
                      label: avatarPath.isEmpty ? '设置头像' : '更换头像',
                      child: GestureDetector(
                        key: PersonaIdentityCard.avatarPickKey,
                        behavior: HitTestBehavior.opaque,
                        onTap: isPickingAvatar ? null : onPickAvatar,
                        child: Stack(
                          clipBehavior: Clip.none,
                          children: <Widget>[
                            LunaCharacterAvatar(
                              cardId: cardId,
                              displayName: liveName,
                              avatarPath: avatarPath,
                              size: 56.0,
                            ),
                            Positioned(
                              right: -2.0,
                              bottom: -2.0,
                              child: DecoratedBox(
                                decoration: ShapeDecoration(
                                  color: badgeFill,
                                  shape: CircleBorder(
                                    side: BorderSide(
                                      color: badgeRing,
                                      width: 1.8,
                                    ),
                                  ),
                                ),
                                child: SizedBox.square(
                                  dimension: 21.0,
                                  child: Center(
                                    child: LunaGlyph.camera(
                                      size: 11.5,
                                      color: mutedInk,
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                    const SizedBox(width: 15.0),
                    Expanded(
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: <Widget>[
                          Text(
                            liveName,
                            key: PersonaIdentityCard.avatarTitleKey,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              color: foreground,
                              fontSize: 17.0,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                          const SizedBox(height: 2.0),
                          Text(
                            avatarPath.isEmpty ? '点击头像设置' : '点击头像更换',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(color: mutedInk, fontSize: 12.5),
                          ),
                        ],
                      ),
                    ),
                    if (avatarPath.isNotEmpty) ...<Widget>[
                      const SizedBox(width: 8.0),
                      prism.PressSurface(
                        key: PersonaIdentityCard.avatarClearKey,
                        fill: const Color(0x00000000),
                        shape: prism.AppShape.full,
                        inkColor: mutedInk,
                        inert: isPickingAvatar,
                        showsHover: !isPickingAvatar,
                        padding: const EdgeInsets.symmetric(
                          horizontal: 10.0,
                          vertical: 8.0,
                        ),
                        onPressed: isPickingAvatar ? null : onClearAvatar,
                        child: Text(
                          '清除',
                          style: TextStyle(
                            color: mutedInk,
                            fontSize: 13.0,
                            fontWeight: FontWeight.w500,
                          ),
                        ),
                      ),
                    ],
                  ],
                );
              },
            ),
          ),
          const LunaGlassCardDivider(),
          _IdentityTextRow(
            fieldKey: PersonaIdentityCard.nameFieldKey,
            label: '角色名称',
            controller: nameController,
            hint: isCreating ? defaultDraftName : 'Luna',
          ),
          const LunaGlassCardDivider(),
          _IdentityTextRow(
            fieldKey: PersonaIdentityCard.remarkNameFieldKey,
            label: '备注名称',
            controller: remarkNameController,
            hint: '留空则显示角色名称…',
          ),
          const LunaGlassCardDivider(),
          _IdentityTextRow(
            fieldKey: PersonaIdentityCard.descriptionFieldKey,
            label: '角色简介',
            controller: descriptionController,
            hint: '一句话概括TA是谁…',
            fontSize: 14.0,
          ),
        ],
      ),
    );
  }
}

class _IdentityTextRow extends StatelessWidget {
  const _IdentityTextRow({
    required this.fieldKey,
    required this.label,
    required this.controller,
    required this.hint,
    this.fontSize = 14.5,
  });

  final Key fieldKey;
  final String label;
  final TextEditingController controller;
  final String hint;
  final double fontSize;

  @override
  Widget build(BuildContext context) {
    final bool isStandard = LunaSurface.isStandardOf(context);
    final Color foreground = LunaBackdropStyle.glassForegroundOf(context);
    final Color hintColor = isStandard
        ? prism.Theme.of(context).colorScheme.onSurfaceVariant.withValues(
            alpha: 0.72,
          )
        : foreground.withAlpha(0x9E);
    return Padding(
      padding: const EdgeInsets.fromLTRB(18.0, 13.0, 18.0, 13.0),
      child: Row(
        children: <Widget>[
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
                hintStyle: TextStyle(color: hintColor, fontSize: fontSize - 0.5),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
