import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/widgets/luna_text_menu.dart';
import 'package:luna/screens/character_memory_screen.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_page_route.dart';

/// Operit-inspired fullscreen OLED Liquid Glass AI Roleplay `人设` (Character Card)
/// studio supporting multiple character cards, structured roleplay fields,
/// opening statement, dialogue style, advanced custom instructions, and private notes.
class PersonaScreen extends StatefulWidget {
  const PersonaScreen({super.key});

  static const Key screenKey = Key('luna_persona_screen');
  static const Key backButtonKey = Key('luna_persona_back');
  static const Key saveButtonKey = Key('luna_persona_save');
  static const Key currentPersonaKey = Key('luna_persona_current_selector');
  static const Key memorySummaryEntryKey = Key('luna_persona_memory_entry');
  static const Key addCardButtonKey = Key('luna_persona_add_card');
  static const Key nameFieldKey = Key('luna_persona_name');
  static const Key remarkNameFieldKey = Key('luna_persona_remark_name');
  static const Key descriptionFieldKey = Key('luna_persona_description');
  static const Key promptFieldKey = Key('luna_persona_prompt');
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
  late final TextEditingController _chatStyleController;
  late final TextEditingController _advancedController;
  late final TextEditingController _marksController;

  late String _editingCardId;
  bool _editingIsDefault = true;
  bool _isSaving = false;

  @override
  void initState() {
    super.initState();
    final CharacterCardDto active = LunaRustBridge.activeCharacterCard;
    _editingCardId = active.id;
    _editingIsDefault = active.isDefault;
    _nameController = TextEditingController(text: active.name);
    _remarkNameController = TextEditingController(text: active.remarkName);
    _descriptionController = TextEditingController(text: active.description);
    _settingController = TextEditingController(text: active.characterSetting);
    _chatStyleController = TextEditingController(text: active.chatStyle);
    _advancedController = TextEditingController(text: active.advancedPrompt);
    _marksController = TextEditingController(text: active.marks);
  }

  @override
  void dispose() {
    dismissLunaToast();
    _scrollController.dispose();
    _nameController.dispose();
    _remarkNameController.dispose();
    _descriptionController.dispose();
    _settingController.dispose();
    _chatStyleController.dispose();
    _advancedController.dispose();
    _marksController.dispose();
    super.dispose();
  }

  void _loadCardIntoControllers(CharacterCardDto card) {
    _editingCardId = card.id;
    _editingIsDefault = card.isDefault;
    _nameController.text = card.name;
    _remarkNameController.text = card.remarkName;
    _descriptionController.text = card.description;
    _settingController.text = card.characterSetting;
    _chatStyleController.text = card.chatStyle;
    _advancedController.text = card.advancedPrompt;
    _marksController.text = card.marks;
  }

  Future<void> _createNewCard() async {
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    final int nextNum = LunaRustBridge.personaLibrary.value.cards.length + 1;
    await LunaRustBridge.saveCharacterCardEntry(
      CharacterCardDto(
        id: '',
        name: '新角色 $nextNum',
        remarkName: '',
        description: '',
        characterSetting: '',
        openingStatement: '',
        chatStyle: '',
        advancedPrompt: '',
        marks: '',
        isDefault: false,
      ),
      setActive: true,
    );
    if (!mounted) return;
    setState(
      () => _loadCardIntoControllers(LunaRustBridge.activeCharacterCard),
    );
    showLunaToast(context, '已新建角色卡');
  }

  Future<void> _deleteCurrentCard() async {
    if (_editingIsDefault) return;
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    try {
      await LunaRustBridge.deleteCharacterCardEntry(_editingCardId);
      if (!mounted) return;
      setState(
        () => _loadCardIntoControllers(LunaRustBridge.activeCharacterCard),
      );
      showLunaToast(context, '已删除角色卡');
    } catch (e) {
      if (mounted) {
        showLunaToast(context, '$e', isError: true);
      }
    }
  }

  Future<void> _handleSave() async {
    if (_isSaving) return;
    HapticFeedback.selectionClick();
    FocusManager.instance.primaryFocus?.unfocus();
    setState(() => _isSaving = true);
    try {
      await LunaRustBridge.saveCharacterCardEntry(
        CharacterCardDto(
          id: _editingCardId,
          name: _nameController.text,
          remarkName: _remarkNameController.text,
          description: _descriptionController.text,
          characterSetting: _settingController.text,
          openingStatement: '',
          chatStyle: _chatStyleController.text,
          advancedPrompt: _advancedController.text,
          marks: _marksController.text,
          isDefault: _editingIsDefault,
        ),
        setActive: true,
      );
      if (mounted) {
        final CharacterCardDto active = LunaRustBridge.activeCharacterCard;
        setState(() => _loadCardIntoControllers(active));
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

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safe = MediaQuery.paddingOf(context);
    final double headerClearance = safe.top + 82.0;

    return ValueListenableBuilder<PersonaLibraryDto>(
      valueListenable: LunaRustBridge.personaLibrary,
      builder: (BuildContext context, PersonaLibraryDto library, _) {
        return Scaffold(
          key: PersonaScreen.screenKey,
          backgroundColor: LunaColors.pureBlack,
          body: LunaPageBackdrop(
            isChat: false,
            child: Stack(
              children: <Widget>[
                Positioned.fill(
                  child: LiquidGlassTransformScope(
                    repaint: _scrollController,
                    child: GestureDetector(
                      behavior: HitTestBehavior.translucent,
                      onTap: () =>
                          FocusManager.instance.primaryFocus?.unfocus(),
                      child: ListView(
                        controller: _scrollController,
                        physics: const BouncingScrollPhysics(
                          parent: AlwaysScrollableScrollPhysics(),
                        ),
                        padding: EdgeInsets.fromLTRB(
                          16.0,
                          headerClearance,
                          16.0,
                          safe.bottom + 36.0,
                        ),
                        children: <Widget>[
                          // Unified global character card selector (`当前人设`), matching Settings
                          LunaCurrentPersonaDropletBar(
                            barKey: PersonaScreen.currentPersonaKey,
                            rimAngleRad: 0.28,
                            onCardSelected: (CharacterCardDto picked) {
                              if (!mounted) return;
                              setState(() => _loadCardIntoControllers(picked));
                              WidgetsBinding.instance.addPostFrameCallback((_) {
                                LiquidGlassFastMotion.notifyLayoutShift();
                              });
                            },
                            onCreateNewCard: _createNewCard,
                          ),

                          const SizedBox(height: 14.0),

                          // Per-character isolated Memory Vault & Summary entry (`记忆摘要`)
                          ValueListenableBuilder<CharacterMemoryVaultDto>(
                            valueListenable:
                                LunaRustBridge.activeCharacterMemory,
                            builder:
                                (
                                  BuildContext context,
                                  CharacterMemoryVaultDto vault,
                                  _,
                                ) {
                                  final int count = vault.entries
                                      .where((entry) => entry.active)
                                      .length;
                                  final String trailing = count > 0
                                      ? '$count 条'
                                      : (vault.summary.trim().isNotEmpty
                                            ? '已记录'
                                            : '暂无');
                                  return LiquidGlassCard(
                                    borderRadius: 26.0,
                                    rimIntensity: 0.60,
                                    frostStrength: 0.38,
                                    rimAngleRad: 0.44,
                                    interactive: true,
                                    onTap: () {
                                      HapticFeedback.selectionClick();
                                      FocusManager.instance.primaryFocus
                                          ?.unfocus();
                                      Navigator.of(context).push<void>(
                                        LunaGlassPageRoute<void>(
                                          builder: (_) =>
                                              const CharacterMemoryScreen(),
                                        ),
                                      );
                                    },
                                    child: Padding(
                                      key: PersonaScreen.memorySummaryEntryKey,
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: 18.0,
                                        vertical: 16.0,
                                      ),
                                      child: Row(
                                        children: <Widget>[
                                          const LunaGlyph.memory(
                                            size: 19.5,
                                            color: LunaColors.pureWhite,
                                          ),
                                          const SizedBox(width: 12.0),
                                          const Text(
                                            '记忆摘要',
                                            style: TextStyle(
                                              color: LunaColors.pureWhite,
                                              fontSize: 15.2,
                                              fontWeight: FontWeight.w600,
                                            ),
                                          ),
                                          const Spacer(),
                                          Text(
                                            trailing,
                                            style: const TextStyle(
                                              color: Color(0x78FFFFFF),
                                              fontSize: 13.5,
                                            ),
                                          ),
                                          const SizedBox(width: 6.0),
                                          const LunaGlyph.chevronRight(
                                            size: 15.5,
                                          ),
                                        ],
                                      ),
                                    ),
                                  );
                                },
                          ),

                          const SizedBox(height: 16.0),

                          // Single stable form card stack (avoids duplicating 8 BackdropFilter
                          // glass cards simultaneously during card switches for silky 120Hz motion).
                          Column(
                            children: <Widget>[
                              // Card 1: 角色名称 & 角色简介
                              LiquidGlassCard(
                                borderRadius: 26.0,
                                rimIntensity: 0.60,
                                frostStrength: 0.38,
                                rimAngleRad: -0.40,
                                child: Column(
                                  children: <Widget>[
                                    Padding(
                                      padding: const EdgeInsets.fromLTRB(
                                        18.0,
                                        13.0,
                                        16.0,
                                        13.0,
                                      ),
                                      child: Row(
                                        children: <Widget>[
                                          const LunaGlyph.persona(size: 19.5),
                                          const SizedBox(width: 12.0),
                                          const Text(
                                            '角色名称',
                                            style: TextStyle(
                                              color: LunaColors.pureWhite,
                                              fontSize: 15.0,
                                              fontWeight: FontWeight.w600,
                                            ),
                                          ),
                                          const SizedBox(width: 14.0),
                                          Expanded(
                                            child: TextField(
                                              contextMenuBuilder:
                                                  buildLunaTextMenu,
                                              key: PersonaScreen.nameFieldKey,
                                              controller: _nameController,
                                              textAlign: TextAlign.end,
                                              style: const TextStyle(
                                                color: LunaColors.primaryText,
                                                fontSize: 14.5,
                                              ),
                                              decoration: const InputDecoration(
                                                isDense: true,
                                                border: InputBorder.none,
                                                contentPadding:
                                                    EdgeInsets.symmetric(
                                                      vertical: 4.0,
                                                    ),
                                                hintText: 'Luna',
                                                hintStyle: TextStyle(
                                                  color: Color(0x4AFFFFFF),
                                                  fontSize: 14.0,
                                                ),
                                              ),
                                            ),
                                          ),
                                        ],
                                      ),
                                    ),
                                    const LunaGlassCardDivider(indent: 50.0),
                                    Padding(
                                      padding: const EdgeInsets.fromLTRB(
                                        18.0,
                                        13.0,
                                        16.0,
                                        13.0,
                                      ),
                                      child: Row(
                                        children: <Widget>[
                                          const LunaGlyph.sparkleStar(
                                            size: 18.5,
                                            color: LunaColors.pureWhite,
                                          ),
                                          const SizedBox(width: 12.0),
                                          const Text(
                                            '备注名称',
                                            style: TextStyle(
                                              color: LunaColors.pureWhite,
                                              fontSize: 15.0,
                                              fontWeight: FontWeight.w600,
                                            ),
                                          ),
                                          const SizedBox(width: 14.0),
                                          Expanded(
                                            child: TextField(
                                              contextMenuBuilder:
                                                  buildLunaTextMenu,
                                              key: PersonaScreen
                                                  .remarkNameFieldKey,
                                              controller: _remarkNameController,
                                              textAlign: TextAlign.end,
                                              style: const TextStyle(
                                                color: LunaColors.primaryText,
                                                fontSize: 14.5,
                                              ),
                                              decoration: const InputDecoration(
                                                isDense: true,
                                                border: InputBorder.none,
                                                contentPadding:
                                                    EdgeInsets.symmetric(
                                                      vertical: 4.0,
                                                    ),
                                                hintText: '留空则显示角色名称…',
                                                hintStyle: TextStyle(
                                                  color: Color(0x4AFFFFFF),
                                                  fontSize: 13.5,
                                                ),
                                              ),
                                            ),
                                          ),
                                        ],
                                      ),
                                    ),
                                    const LunaGlassCardDivider(indent: 50.0),
                                    Padding(
                                      padding: const EdgeInsets.fromLTRB(
                                        18.0,
                                        13.0,
                                        16.0,
                                        13.0,
                                      ),
                                      child: Row(
                                        children: <Widget>[
                                          const LunaGlyph.info(size: 18.5),
                                          const SizedBox(width: 12.0),
                                          const Text(
                                            '角色简介',
                                            style: TextStyle(
                                              color: LunaColors.pureWhite,
                                              fontSize: 15.0,
                                              fontWeight: FontWeight.w600,
                                            ),
                                          ),
                                          const SizedBox(width: 14.0),
                                          Expanded(
                                            child: TextField(
                                              contextMenuBuilder:
                                                  buildLunaTextMenu,
                                              key: PersonaScreen
                                                  .descriptionFieldKey,
                                              controller:
                                                  _descriptionController,
                                              textAlign: TextAlign.end,
                                              style: const TextStyle(
                                                color: LunaColors.primaryText,
                                                fontSize: 14.0,
                                              ),
                                              decoration: const InputDecoration(
                                                isDense: true,
                                                border: InputBorder.none,
                                                contentPadding:
                                                    EdgeInsets.symmetric(
                                                      vertical: 4.0,
                                                    ),
                                                hintText: '一句话概括角色定位…',
                                                hintStyle: TextStyle(
                                                  color: Color(0x4AFFFFFF),
                                                  fontSize: 13.5,
                                                ),
                                              ),
                                            ),
                                          ),
                                        ],
                                      ),
                                    ),
                                  ],
                                ),
                              ),

                              const SizedBox(height: 16.0),

                              // Card 2: 核心人设设定 (Character Setting)
                              LiquidGlassCard(
                                borderRadius: 26.0,
                                rimIntensity: 0.60,
                                frostStrength: 0.38,
                                rimAngleRad: 0.64,
                                padding: const EdgeInsets.fromLTRB(
                                  18.0,
                                  16.0,
                                  18.0,
                                  16.0,
                                ),
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: <Widget>[
                                    const Row(
                                      children: <Widget>[
                                        LunaGlyph.newChat(size: 18.5),
                                        SizedBox(width: 11.0),
                                        Text(
                                          '核心人设',
                                          style: TextStyle(
                                            color: LunaColors.pureWhite,
                                            fontSize: 15.0,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                      ],
                                    ),
                                    const SizedBox(height: 11.0),
                                    TextField(
                                      contextMenuBuilder: buildLunaTextMenu,
                                      key: PersonaScreen.promptFieldKey,
                                      controller: _settingController,
                                      minLines: 5,
                                      maxLines: 12,
                                      keyboardType: TextInputType.multiline,
                                      style: const TextStyle(
                                        color: LunaColors.primaryText,
                                        fontSize: 14.2,
                                        height: 1.5,
                                      ),
                                      decoration: const InputDecoration(
                                        isDense: true,
                                        border: InputBorder.none,
                                        contentPadding: EdgeInsets.zero,
                                        hintText: '身份、性格、背景故事、与你的关系…',
                                        hintStyle: TextStyle(
                                          color: Color(0x4AFFFFFF),
                                          fontSize: 13.8,
                                        ),
                                      ),
                                    ),
                                  ],
                                ),
                              ),

                              const SizedBox(height: 16.0),

                              // Card 3: 对话风格与称呼 (Operit otherContentChat)
                              LiquidGlassCard(
                                borderRadius: 26.0,
                                rimIntensity: 0.60,
                                frostStrength: 0.38,
                                rimAngleRad: -0.82,
                                padding: const EdgeInsets.fromLTRB(
                                  18.0,
                                  16.0,
                                  18.0,
                                  16.0,
                                ),
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: <Widget>[
                                    const Row(
                                      children: <Widget>[
                                        LunaGlyph.sparkleStar(
                                          size: 18.5,
                                          color: LunaColors.pureWhite,
                                        ),
                                        SizedBox(width: 11.0),
                                        Text(
                                          '对话风格与称呼',
                                          style: TextStyle(
                                            color: LunaColors.pureWhite,
                                            fontSize: 15.0,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                      ],
                                    ),
                                    const SizedBox(height: 10.0),
                                    TextField(
                                      contextMenuBuilder: buildLunaTextMenu,
                                      key: PersonaScreen.chatStyleFieldKey,
                                      controller: _chatStyleController,
                                      minLines: 2,
                                      maxLines: 6,
                                      keyboardType: TextInputType.multiline,
                                      style: const TextStyle(
                                        color: LunaColors.primaryText,
                                        fontSize: 14.0,
                                        height: 1.45,
                                      ),
                                      decoration: const InputDecoration(
                                        isDense: true,
                                        border: InputBorder.none,
                                        contentPadding: EdgeInsets.zero,
                                        hintText: '自称、对你的称呼、口癖、情绪节奏…',
                                        hintStyle: TextStyle(
                                          color: Color(0x4AFFFFFF),
                                          fontSize: 13.5,
                                        ),
                                      ),
                                    ),
                                  ],
                                ),
                              ),

                              const SizedBox(height: 16.0),

                              // Card 4: 高级指令 + 个人备注 (Operit advancedCustomPrompt + marks)
                              LiquidGlassCard(
                                borderRadius: 26.0,
                                rimIntensity: 0.60,
                                frostStrength: 0.38,
                                rimAngleRad: 0.94,
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: <Widget>[
                                    Padding(
                                      padding: const EdgeInsets.fromLTRB(
                                        18.0,
                                        15.0,
                                        18.0,
                                        14.0,
                                      ),
                                      child: Column(
                                        crossAxisAlignment:
                                            CrossAxisAlignment.start,
                                        children: <Widget>[
                                          const Row(
                                            children: <Widget>[
                                              LunaGlyph.customize(size: 18.5),
                                              SizedBox(width: 11.0),
                                              Text(
                                                '高级自定义指令',
                                                style: TextStyle(
                                                  color: LunaColors.pureWhite,
                                                  fontSize: 15.0,
                                                  fontWeight: FontWeight.w600,
                                                ),
                                              ),
                                            ],
                                          ),
                                          const SizedBox(height: 9.0),
                                          TextField(
                                            contextMenuBuilder:
                                                buildLunaTextMenu,
                                            key: PersonaScreen
                                                .advancedPromptFieldKey,
                                            controller: _advancedController,
                                            minLines: 2,
                                            maxLines: 6,
                                            keyboardType:
                                                TextInputType.multiline,
                                            style: const TextStyle(
                                              color: LunaColors.primaryText,
                                              fontSize: 14.0,
                                              height: 1.45,
                                            ),
                                            decoration: const InputDecoration(
                                              isDense: true,
                                              border: InputBorder.none,
                                              contentPadding: EdgeInsets.zero,
                                              hintText: '扮演边界、禁止事项或额外系统引导词…',
                                              hintStyle: TextStyle(
                                                color: Color(0x4AFFFFFF),
                                                fontSize: 13.5,
                                              ),
                                            ),
                                          ),
                                        ],
                                      ),
                                    ),
                                    const LunaGlassCardDivider(indent: 50.0),
                                    Padding(
                                      padding: const EdgeInsets.fromLTRB(
                                        18.0,
                                        14.0,
                                        18.0,
                                        15.0,
                                      ),
                                      child: Column(
                                        crossAxisAlignment:
                                            CrossAxisAlignment.start,
                                        children: <Widget>[
                                          const Row(
                                            children: <Widget>[
                                              LunaGlyph.shield(size: 18.5),
                                              SizedBox(width: 11.0),
                                              Text(
                                                '个人备注',
                                                style: TextStyle(
                                                  color: LunaColors.pureWhite,
                                                  fontSize: 15.0,
                                                  fontWeight: FontWeight.w600,
                                                ),
                                              ),
                                            ],
                                          ),
                                          const SizedBox(height: 9.0),
                                          TextField(
                                            contextMenuBuilder:
                                                buildLunaTextMenu,
                                            key: PersonaScreen.marksFieldKey,
                                            controller: _marksController,
                                            minLines: 1,
                                            maxLines: 4,
                                            keyboardType:
                                                TextInputType.multiline,
                                            style: const TextStyle(
                                              color: LunaColors.primaryText,
                                              fontSize: 14.0,
                                              height: 1.45,
                                            ),
                                            decoration: const InputDecoration(
                                              isDense: true,
                                              border: InputBorder.none,
                                              contentPadding: EdgeInsets.zero,
                                              hintText: '仅本地记录，不会发给模型…',
                                              hintStyle: TextStyle(
                                                color: Color(0x4AFFFFFF),
                                                fontSize: 13.5,
                                              ),
                                            ),
                                          ),
                                        ],
                                      ),
                                    ),
                                  ],
                                ),
                              ),

                              AnimatedSize(
                                duration: const Duration(milliseconds: 280),
                                curve: const Cubic(0.20, 0.96, 0.30, 1.0),
                                child: _editingIsDefault
                                    ? const SizedBox.shrink()
                                    : Padding(
                                        padding: const EdgeInsets.only(
                                          top: 16.0,
                                        ),
                                        child: LiquidGlassCard(
                                          borderRadius: 24.0,
                                          rimIntensity: 0.60,
                                          frostStrength: 0.38,
                                          rimAngleRad: -0.52,
                                          interactive: true,
                                          onTap: _deleteCurrentCard,
                                          padding: const EdgeInsets.symmetric(
                                            vertical: 14.0,
                                          ),
                                          child: const Row(
                                            mainAxisAlignment:
                                                MainAxisAlignment.center,
                                            children: <Widget>[
                                              LunaGlyph.trash(
                                                size: 17.5,
                                                color: Color(0xFFC96873),
                                              ),
                                              SizedBox(width: 8.0),
                                              Text(
                                                '删除此角色卡',
                                                style: TextStyle(
                                                  color: Color(0xFFC96873),
                                                  fontSize: 14.5,
                                                  fontWeight: FontWeight.w600,
                                                ),
                                              ),
                                            ],
                                          ),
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

                Positioned(
                  left: 0.0,
                  right: 0.0,
                  top: 0.0,
                  child: LunaGlassPageHeader(
                    title: '人设',
                    backButtonKey: PersonaScreen.backButtonKey,
                    backRimAngleRad: -0.30,
                    onBack: () => Navigator.of(context).maybePop(),
                    trailing: LiquidGlassCircleButton(
                      key: PersonaScreen.saveButtonKey,
                      size: 46.0,
                      rimIntensity: 0.68,
                      rimAngleRad: 0.52,
                      motion: LiquidButtonMotion.composeJelly,
                      semanticsLabel: '保存角色卡',
                      onTap: _handleSave,
                      child: const LunaGlyph.check(
                        size: 20.0,
                        color: LunaColors.pureWhite,
                      ),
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
