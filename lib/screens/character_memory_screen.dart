import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';

/// Fullscreen OLED Liquid Glass per-character memory vault & living summary
/// viewer (`记忆摘要`). Each character card maintains an isolated long-term
/// memory store with atomic facts, living summary, pinning, editing, and
/// one-tap reflection refresh.
class CharacterMemoryScreen extends StatefulWidget {
  const CharacterMemoryScreen({super.key});

  static const Key screenKey = Key('luna_character_memory_screen');
  static const Key backButtonKey = Key('luna_memory_back');
  static const Key addButtonKey = Key('luna_memory_add');
  static const Key refreshSummaryKey = Key('luna_memory_refresh_summary');
  static const Key editSummaryKey = Key('luna_memory_edit_summary');
  static const Key summaryCardKey = Key('luna_memory_summary_card');
  static const Key clearAllKey = Key('luna_memory_clear_all');

  @override
  State<CharacterMemoryScreen> createState() => _CharacterMemoryScreenState();
}

class _CharacterMemoryScreenState extends State<CharacterMemoryScreen> {
  final ScrollController _scrollController = ScrollController();

  static const List<String> _filterLabels = <String>[
    '全部',
    '画像',
    '事实',
    '关系',
    '约定',
  ];

  int _filterIndex = 0;
  bool _isRefreshingSummary = false;

  @override
  void initState() {
    super.initState();
    unawaited(LunaRustBridge.loadMemoryVault());
  }

  @override
  void dispose() {
    dismissLunaToast();
    _scrollController.dispose();
    super.dispose();
  }

  List<MemoryEntryDto> _filteredEntries(List<MemoryEntryDto> all) {
    if (_filterIndex == 0) return all;
    final MemoryCategory target = switch (_filterIndex) {
      1 => MemoryCategory.profile,
      2 => MemoryCategory.fact,
      3 => MemoryCategory.relationship,
      _ => MemoryCategory.promise,
    };
    return all
        .where((MemoryEntryDto e) => e.category == target)
        .toList(growable: false);
  }

  Future<void> _handleRefreshSummary(CharacterMemoryVaultDto vault) async {
    if (_isRefreshingSummary) return;
    if (vault.entries.isEmpty) {
      showLunaToast(context, '暂无记忆可整理');
      return;
    }
    HapticFeedback.selectionClick();
    setState(() => _isRefreshingSummary = true);
    try {
      await LunaRustBridge.regenerateMemorySummary(
        cardId: vault.cardId,
        useRemoteLlm: LunaRustBridge.isLiveProviderReady,
      );
      if (mounted) {
        showLunaToast(context, '已整理记忆摘要');
      }
    } catch (e) {
      if (mounted) {
        showLunaToast(context, '$e', isError: true);
      }
    } finally {
      if (mounted) {
        setState(() => _isRefreshingSummary = false);
      }
    }
  }

  Future<void> _showEditSummaryDialog(CharacterMemoryVaultDto vault) async {
    HapticFeedback.selectionClick();
    final TextEditingController ctrl = TextEditingController(
      text: vault.summary,
    );
    final String? saved = await showDialog<String>(
      context: context,
      barrierColor: const Color(0xBD000000),
      builder: (BuildContext dialogContext) {
        return Dialog(
          backgroundColor: Colors.transparent,
          insetPadding: const EdgeInsets.symmetric(horizontal: 20.0),
          child: LiquidGlassCard(
            borderRadius: 28.0,
            rimIntensity: 0.62,
            frostStrength: 0.44,
            rimAngleRad: 0.35,
            padding: const EdgeInsets.fromLTRB(20.0, 20.0, 20.0, 16.0),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                const Text(
                  '编辑记忆摘要',
                  style: TextStyle(
                    color: LunaColors.pureWhite,
                    fontSize: 16.0,
                    fontWeight: FontWeight.w700,
                  ),
                ),
                const SizedBox(height: 12.0),
                Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 14.0,
                    vertical: 10.0,
                  ),
                  decoration: BoxDecoration(
                    color: const Color(0x14FFFFFF),
                    borderRadius: BorderRadius.circular(18.0),
                    border: Border.all(
                      color: const Color(0x1EFFFFFF),
                      width: 0.7,
                    ),
                  ),
                  child: TextField(
                    controller: ctrl,
                    autofocus: true,
                    minLines: 4,
                    maxLines: 9,
                    style: const TextStyle(
                      color: LunaColors.pureWhite,
                      fontSize: 14.0,
                      height: 1.5,
                    ),
                    decoration: const InputDecoration(
                      isDense: true,
                      border: InputBorder.none,
                      contentPadding: EdgeInsets.zero,
                      hintText: '写下希望此角色长期记住的核心摘要…',
                      hintStyle: TextStyle(
                        color: Color(0x52FFFFFF),
                        fontSize: 13.5,
                      ),
                    ),
                  ),
                ),
                const SizedBox(height: 16.0),
                Row(
                  mainAxisAlignment: MainAxisAlignment.end,
                  children: <Widget>[
                    _DialogPillButton(
                      label: '取消',
                      onTap: () => Navigator.of(dialogContext).pop(),
                    ),
                    const SizedBox(width: 10.0),
                    _DialogPillButton(
                      label: '保存',
                      accent: Color(
                        LunaRustBridge.appearanceConfig.value.accentColor,
                      ),
                      onTap: () => Navigator.of(dialogContext).pop(ctrl.text),
                    ),
                  ],
                ),
              ],
            ),
          ),
        );
      },
    );
    ctrl.dispose();
    if (saved == null || !mounted) return;
    await LunaRustBridge.saveMemorySummary(
      cardId: vault.cardId,
      summary: saved,
    );
    if (mounted) {
      showLunaToast(context, '已保存记忆摘要');
    }
  }

  Future<void> _showEntryEditorDialog(
    CharacterMemoryVaultDto vault, {
    MemoryEntryDto? existing,
  }) async {
    HapticFeedback.selectionClick();
    final TextEditingController ctrl = TextEditingController(
      text: existing?.content ?? '',
    );
    MemoryCategory category = existing?.category ?? MemoryCategory.profile;
    bool pinned = existing?.pinned ?? false;

    final Color accent = Color(
      LunaRustBridge.appearanceConfig.value.accentColor,
    );

    final bool? confirmed = await showDialog<bool>(
      context: context,
      barrierColor: const Color(0xBD000000),
      builder: (BuildContext dialogContext) {
        return StatefulBuilder(
          builder: (BuildContext ctx, StateSetter setLocal) {
            final int catIdx = switch (category) {
              MemoryCategory.profile => 0,
              MemoryCategory.fact => 1,
              MemoryCategory.relationship => 2,
              MemoryCategory.promise => 3,
              MemoryCategory.episode => 1,
            };
            return Dialog(
              backgroundColor: Colors.transparent,
              insetPadding: const EdgeInsets.symmetric(horizontal: 20.0),
              child: LiquidGlassCard(
                borderRadius: 28.0,
                rimIntensity: 0.62,
                frostStrength: 0.44,
                rimAngleRad: -0.35,
                padding: const EdgeInsets.fromLTRB(20.0, 20.0, 20.0, 16.0),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Text(
                      existing == null ? '新增记忆' : '编辑记忆',
                      style: const TextStyle(
                        color: LunaColors.pureWhite,
                        fontSize: 16.0,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    const SizedBox(height: 12.0),
                    LunaSlidingLiquidSegment(
                      labels: const <String>['画像', '事实', '关系', '约定'],
                      selectedIndex: catIdx,
                      accent: accent,
                      height: 32.0,
                      fontSize: 12.5,
                      onSelected: (int i) {
                        HapticFeedback.selectionClick();
                        setLocal(() {
                          category = switch (i) {
                            0 => MemoryCategory.profile,
                            1 => MemoryCategory.fact,
                            2 => MemoryCategory.relationship,
                            _ => MemoryCategory.promise,
                          };
                        });
                      },
                    ),
                    const SizedBox(height: 12.0),
                    Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 14.0,
                        vertical: 10.0,
                      ),
                      decoration: BoxDecoration(
                        color: const Color(0x14FFFFFF),
                        borderRadius: BorderRadius.circular(18.0),
                        border: Border.all(
                          color: const Color(0x1EFFFFFF),
                          width: 0.7,
                        ),
                      ),
                      child: TextField(
                        controller: ctrl,
                        autofocus: true,
                        minLines: 2,
                        maxLines: 5,
                        style: const TextStyle(
                          color: LunaColors.pureWhite,
                          fontSize: 14.0,
                          height: 1.45,
                        ),
                        decoration: const InputDecoration(
                          isDense: true,
                          border: InputBorder.none,
                          contentPadding: EdgeInsets.zero,
                          hintText: '例如：喜欢冰拿铁、对花生过敏、周六晚8点见面…',
                          hintStyle: TextStyle(
                            color: Color(0x52FFFFFF),
                            fontSize: 13.2,
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 12.0),
                    GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onTap: () {
                        HapticFeedback.selectionClick();
                        setLocal(() => pinned = !pinned);
                      },
                      child: Row(
                        children: <Widget>[
                          LunaSparkleStarGlyph(
                            size: 16.0,
                            color: pinned ? accent : const Color(0x55FFFFFF),
                            filled: pinned,
                          ),
                          const SizedBox(width: 8.0),
                          Text(
                            '置顶为核心记忆',
                            style: TextStyle(
                              color: pinned
                                  ? LunaColors.pureWhite
                                  : const Color(0x88FFFFFF),
                              fontSize: 13.5,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(height: 16.0),
                    Row(
                      mainAxisAlignment: MainAxisAlignment.end,
                      children: <Widget>[
                        _DialogPillButton(
                          label: '取消',
                          onTap: () => Navigator.of(dialogContext).pop(false),
                        ),
                        const SizedBox(width: 10.0),
                        _DialogPillButton(
                          label: '保存',
                          accent: accent,
                          onTap: () => Navigator.of(dialogContext).pop(true),
                        ),
                      ],
                    ),
                  ],
                ),
              ),
            );
          },
        );
      },
    );

    final String text = ctrl.text.trim();
    ctrl.dispose();
    if (confirmed != true || text.isEmpty || !mounted) return;

    try {
      await LunaRustBridge.saveMemoryEntry(
        cardId: vault.cardId,
        entryId: existing?.id ?? '',
        category: category,
        content: text,
        importance: pinned ? 5 : (existing?.importance ?? 4),
        pinned: pinned,
      );
      if (mounted) {
        showLunaToast(context, existing == null ? '已存入记忆库' : '已更新记忆');
      }
    } catch (e) {
      if (mounted) {
        showLunaToast(context, '$e', isError: true);
      }
    }
  }

  Future<void> _confirmClearVault(CharacterMemoryVaultDto vault) async {
    HapticFeedback.selectionClick();
    final bool? confirmed = await showDialog<bool>(
      context: context,
      barrierColor: const Color(0xBD000000),
      builder: (BuildContext dialogContext) {
        return Dialog(
          backgroundColor: Colors.transparent,
          insetPadding: const EdgeInsets.symmetric(horizontal: 28.0),
          child: LiquidGlassCard(
            borderRadius: 28.0,
            rimIntensity: 0.60,
            frostStrength: 0.44,
            padding: const EdgeInsets.fromLTRB(22.0, 22.0, 22.0, 18.0),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text(
                  '清空「${vault.cardName}」记忆',
                  style: const TextStyle(
                    color: LunaColors.pureWhite,
                    fontSize: 16.0,
                    fontWeight: FontWeight.w700,
                  ),
                ),
                const SizedBox(height: 8.0),
                const Text(
                  '仅清空此角色卡的独立记忆库与摘要，不影响其他角色卡。',
                  style: TextStyle(
                    color: Color(0x96FFFFFF),
                    fontSize: 13.5,
                    height: 1.45,
                  ),
                ),
                const SizedBox(height: 18.0),
                Row(
                  mainAxisAlignment: MainAxisAlignment.end,
                  children: <Widget>[
                    _DialogPillButton(
                      label: '取消',
                      onTap: () => Navigator.of(dialogContext).pop(false),
                    ),
                    const SizedBox(width: 10.0),
                    _DialogPillButton(
                      label: '清空',
                      accent: const Color(0xFFC96873),
                      onTap: () => Navigator.of(dialogContext).pop(true),
                    ),
                  ],
                ),
              ],
            ),
          ),
        );
      },
    );
    if (confirmed != true || !mounted) return;
    await LunaRustBridge.wipeCharacterMemory(cardId: vault.cardId);
    if (mounted) {
      showLunaToast(context, '已清空此角色记忆');
    }
  }

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safe = MediaQuery.paddingOf(context);
    final double headerClearance = safe.top + 82.0;

    return ValueListenableBuilder<AppearanceConfigDto>(
      valueListenable: LunaRustBridge.appearanceConfig,
      builder: (BuildContext context, AppearanceConfigDto appearance, _) {
        final Color accent = Color(appearance.accentColor);
        return ValueListenableBuilder<CharacterMemoryVaultDto>(
          valueListenable: LunaRustBridge.activeCharacterMemory,
          builder: (BuildContext context, CharacterMemoryVaultDto vault, _) {
            final List<MemoryEntryDto> visibleEntries = _filteredEntries(
              vault.entries,
            );
            final bool hasAnyContent =
                vault.summary.trim().isNotEmpty || vault.entries.isNotEmpty;

            return Scaffold(
              key: CharacterMemoryScreen.screenKey,
              backgroundColor: LunaColors.pureBlack,
              body: LunaPageBackdrop(
                isChat: false,
                child: Stack(
                  children: <Widget>[
                    Positioned.fill(
                      child: LiquidGlassTransformScope(
                        repaint: _scrollController,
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
                            // Unified global character card selector (`当前人设`) so user
                            // can inspect each character card's isolated memory vault directly.
                            LunaCurrentPersonaDropletBar(
                              rimAngleRad: 0.28,
                              onCardSelected: (_) {
                                unawaited(
                                  LunaRustBridge.loadMemoryVault().then((_) {
                                    WidgetsBinding.instance
                                        .addPostFrameCallback((_) {
                                          LiquidGlassFastMotion
                                              .notifyLayoutShift();
                                        });
                                  }),
                                );
                              },
                            ),

                            const SizedBox(height: 16.0),

                            // Card 1: Living Memory Summary (`记忆摘要`)
                            LiquidGlassCard(
                              key: CharacterMemoryScreen.summaryCardKey,
                              borderRadius: 26.0,
                              rimIntensity: 0.62,
                              frostStrength: 0.40,
                              rimAngleRad: -0.40,
                              padding: const EdgeInsets.fromLTRB(
                                18.0,
                                16.0,
                                16.0,
                                18.0,
                              ),
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: <Widget>[
                                  Row(
                                    children: <Widget>[
                                      LunaMemoryGlyph(
                                        size: 19.0,
                                        color: accent,
                                      ),
                                      const SizedBox(width: 10.0),
                                      const Text(
                                        '长期记忆摘要',
                                        style: TextStyle(
                                          color: LunaColors.pureWhite,
                                          fontSize: 15.2,
                                          fontWeight: FontWeight.w600,
                                        ),
                                      ),
                                      const Spacer(),
                                      _TinyGlassAction(
                                        actionKey:
                                            CharacterMemoryScreen
                                                .editSummaryKey,
                                        onTap: () =>
                                            _showEditSummaryDialog(vault),
                                        child: const LunaNewChatGlyph(
                                          size: 15.5,
                                          color: Color(0xCCFFFFFF),
                                        ),
                                      ),
                                      const SizedBox(width: 8.0),
                                      _TinyGlassAction(
                                        actionKey:
                                            CharacterMemoryScreen
                                                .refreshSummaryKey,
                                        onTap: () =>
                                            _handleRefreshSummary(vault),
                                        child: _isRefreshingSummary
                                            ? const SizedBox(
                                                width: 14.0,
                                                height: 14.0,
                                                child:
                                                    CircularProgressIndicator(
                                                      strokeWidth: 1.8,
                                                      color:
                                                          LunaColors.pureWhite,
                                                    ),
                                              )
                                            : const LunaRefreshGlyph(
                                                size: 15.5,
                                                color: Color(0xCCFFFFFF),
                                              ),
                                      ),
                                    ],
                                  ),
                                  const SizedBox(height: 13.0),
                                  vault.summary.trim().isEmpty
                                      ? Align(
                                          alignment: Alignment.centerLeft,
                                          child: Text(
                                            '与「${vault.cardName}」对话后，将自动沉淀专属长期记忆与摘要。',
                                            style: const TextStyle(
                                              color: Color(0x68FFFFFF),
                                              fontSize: 13.8,
                                              height: 1.5,
                                            ),
                                          ),
                                        )
                                      : Align(
                                          alignment: Alignment.centerLeft,
                                          child: SelectableText(
                                            vault.summary,
                                            style: const TextStyle(
                                              color: LunaColors.primaryText,
                                              fontSize: 14.0,
                                              height: 1.58,
                                            ),
                                          ),
                                        ),
                                ],
                              ),
                            ),

                            const SizedBox(height: 16.0),

                            // Card 2: Categorized Atomic Memories (`记忆库条目`)
                            LiquidGlassCard(
                              borderRadius: 26.0,
                              rimIntensity: 0.60,
                              frostStrength: 0.39,
                              rimAngleRad: 0.62,
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: <Widget>[
                                  Padding(
                                    padding: const EdgeInsets.fromLTRB(
                                      18.0,
                                      15.0,
                                      18.0,
                                      12.0,
                                    ),
                                    child: Row(
                                      children: <Widget>[
                                        const LunaSparkleStarGlyph(
                                          size: 18.0,
                                          color: LunaColors.pureWhite,
                                        ),
                                        const SizedBox(width: 10.0),
                                        const Text(
                                          '长期记忆库',
                                          style: TextStyle(
                                            color: LunaColors.pureWhite,
                                            fontSize: 15.2,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                        const Spacer(),
                                        Text(
                                          vault.entries.isEmpty
                                              ? '0 条'
                                              : '${vault.entries.length} 条 · ${vault.summary.runes.length} 字',
                                          style: TextStyle(
                                            color: vault.entries.isEmpty
                                                ? const Color(0x58FFFFFF)
                                                : accent,
                                            fontSize: 13.0,
                                            fontWeight: FontWeight.w600,
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                  Padding(
                                    padding: const EdgeInsets.fromLTRB(
                                      14.0,
                                      0.0,
                                      14.0,
                                      14.0,
                                    ),
                                    child: LunaSlidingLiquidSegment(
                                      labels: _filterLabels,
                                      selectedIndex: _filterIndex,
                                      accent: accent,
                                      height: 32.0,
                                      fontSize: 12.2,
                                      onSelected: (int idx) {
                                        HapticFeedback.selectionClick();
                                        setState(() => _filterIndex = idx);
                                        WidgetsBinding.instance
                                            .addPostFrameCallback((_) {
                                              LiquidGlassFastMotion
                                                  .notifyLayoutShift();
                                            });
                                      },
                                    ),
                                  ),
                                  if (visibleEntries.isEmpty)
                                    const Padding(
                                      padding: EdgeInsets.fromLTRB(
                                        18.0,
                                        8.0,
                                        18.0,
                                        22.0,
                                      ),
                                      child: Text(
                                        '当前分类暂无记忆条目',
                                        style: TextStyle(
                                          color: Color(0x58FFFFFF),
                                          fontSize: 13.5,
                                        ),
                                      ),
                                    )
                                  else
                                    ...List<Widget>.generate(
                                      visibleEntries.length,
                                      (int i) {
                                        final MemoryEntryDto entry =
                                            visibleEntries[i];
                                        return Column(
                                          children: <Widget>[
                                            const LunaGlassCardDivider(),
                                            _MemoryEntryRow(
                                              entry: entry,
                                              accent: accent,
                                              onTap: () =>
                                                  _showEntryEditorDialog(
                                                    vault,
                                                    existing: entry,
                                                  ),
                                              onTogglePin: () async {
                                                HapticFeedback.selectionClick();
                                                await LunaRustBridge
                                                    .toggleMemoryPin(
                                                      cardId: vault.cardId,
                                                      entryId: entry.id,
                                                    );
                                              },
                                              onDelete: () async {
                                                HapticFeedback.selectionClick();
                                                await LunaRustBridge
                                                    .removeMemoryEntry(
                                                      cardId: vault.cardId,
                                                      entryId: entry.id,
                                                    );
                                                if (context.mounted) {
                                                  showLunaToast(
                                                    context,
                                                    '已删除记忆',
                                                  );
                                                }
                                              },
                                            ),
                                          ],
                                        );
                                      },
                                    ),
                                ],
                              ),
                            ),

                            if (hasAnyContent)
                              Padding(
                                padding: const EdgeInsets.only(top: 16.0),
                                child: LiquidGlassCard(
                                  key: CharacterMemoryScreen.clearAllKey,
                                  borderRadius: 24.0,
                                  rimIntensity: 0.54,
                                  frostStrength: 0.36,
                                  rimAngleRad: -0.52,
                                  interactive: true,
                                  onTap: () => _confirmClearVault(vault),
                                  padding: const EdgeInsets.symmetric(
                                    vertical: 14.0,
                                  ),
                                  child: const Row(
                                    mainAxisAlignment: MainAxisAlignment.center,
                                    children: <Widget>[
                                      LunaTrashGlyph(
                                        size: 17.5,
                                        color: Color(0xFFC96873),
                                      ),
                                      SizedBox(width: 8.0),
                                      Text(
                                        '清空此角色记忆',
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
                          ],
                        ),
                      ),
                    ),

                    Positioned(
                      left: 0.0,
                      right: 0.0,
                      top: 0.0,
                      child: LunaGlassPageHeader(
                        title: '记忆摘要',
                        backButtonKey: CharacterMemoryScreen.backButtonKey,
                        backRimAngleRad: -0.30,
                        onBack: () => Navigator.of(context).maybePop(),
                        trailing: LiquidGlassCircleButton(
                          key: CharacterMemoryScreen.addButtonKey,
                          size: 46.0,
                          rimIntensity: 0.68,
                          rimAngleRad: 0.52,
                          motion: LiquidButtonMotion.composeJelly,
                          semanticsLabel: '新增记忆',
                          onTap: () => _showEntryEditorDialog(vault),
                          child: const LunaPlusGlyph(
                            size: 19.0,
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
      },
    );
  }
}

class _MemoryEntryRow extends StatelessWidget {
  const _MemoryEntryRow({
    required this.entry,
    required this.accent,
    required this.onTap,
    required this.onTogglePin,
    required this.onDelete,
  });

  final MemoryEntryDto entry;
  final Color accent;
  final VoidCallback onTap;
  final VoidCallback onTogglePin;
  final VoidCallback onDelete;

  @override
  Widget build(BuildContext context) {
    final String catLabel = LunaRustBridge.memoryCategoryLabel(entry.category);
    return Material(
      color: Colors.transparent,
      child: InkWell(
        onTap: onTap,
        splashColor: const Color(0x14FFFFFF),
        highlightColor: const Color(0x0AFFFFFF),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(18.0, 13.0, 12.0, 13.0),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Container(
                margin: const EdgeInsets.only(top: 1.5),
                padding: const EdgeInsets.symmetric(
                  horizontal: 8.0,
                  vertical: 3.0,
                ),
                decoration: BoxDecoration(
                  color: entry.pinned
                      ? accent.withAlpha(0x30)
                      : const Color(0x14FFFFFF),
                  borderRadius: BorderRadius.circular(10.0),
                  border: Border.all(
                    color: entry.pinned
                        ? accent.withAlpha(0x52)
                        : const Color(0x1EFFFFFF),
                    width: 0.65,
                  ),
                ),
                child: Text(
                  catLabel,
                  style: TextStyle(
                    color: entry.pinned ? accent : const Color(0xB8FFFFFF),
                    fontSize: 11.2,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              const SizedBox(width: 11.0),
              Expanded(
                child: Text(
                  entry.content,
                  style: const TextStyle(
                    color: LunaColors.primaryText,
                    fontSize: 13.9,
                    height: 1.48,
                  ),
                ),
              ),
              const SizedBox(width: 4.0),
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: onTogglePin,
                child: Padding(
                  padding: const EdgeInsets.all(6.0),
                  child: LunaSparkleStarGlyph(
                    size: 16.0,
                    color: entry.pinned ? accent : const Color(0x45FFFFFF),
                    filled: entry.pinned,
                  ),
                ),
              ),
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: onDelete,
                child: const Padding(
                  padding: EdgeInsets.all(6.0),
                  child: LunaTrashGlyph(
                    size: 15.5,
                    color: Color(0xFFC96873),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _TinyGlassAction extends StatelessWidget {
  const _TinyGlassAction({
    this.actionKey,
    required this.onTap,
    required this.child,
  });

  final Key? actionKey;
  final VoidCallback onTap;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      key: actionKey,
      behavior: HitTestBehavior.opaque,
      onTap: onTap,
      child: Container(
        width: 32.0,
        height: 32.0,
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color: const Color(0x14FFFFFF),
          borderRadius: BorderRadius.circular(16.0),
          border: Border.all(color: const Color(0x1EFFFFFF), width: 0.65),
        ),
        child: child,
      ),
    );
  }
}

class _DialogPillButton extends StatelessWidget {
  const _DialogPillButton({
    required this.label,
    required this.onTap,
    this.accent,
  });

  final String label;
  final VoidCallback onTap;
  final Color? accent;

  @override
  Widget build(BuildContext context) {
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 18.0, vertical: 9.0),
        decoration: BoxDecoration(
          color: accent != null
              ? accent!.withAlpha(0x3D)
              : const Color(0x16FFFFFF),
          borderRadius: BorderRadius.circular(20.0),
          border: Border.all(
            color: accent != null
                ? accent!.withAlpha(0x66)
                : const Color(0x22FFFFFF),
            width: 0.7,
          ),
        ),
        child: Text(
          label,
          style: TextStyle(
            color: accent != null ? LunaColors.pureWhite : LunaColors.primaryText,
            fontSize: 13.8,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    );
  }
}
