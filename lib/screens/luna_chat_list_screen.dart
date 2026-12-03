import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/services/luna_directive_sanitizer.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_floating_navigation_dock.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_liquid_droplet_button.dart';
import 'package:luna/widgets/luna_soft_scroll_edges.dart';

/// Formats a message timestamp into a concise WeChat-style list label:
/// `凌晨H:mm` / `HH:mm` for today, `昨天`, `周一`..`周日`, `M月d日`, or `yyyy/M/d`.
String formatLunaChatListTime(int? sentAtMs, {DateTime? now}) {
  if (sentAtMs == null || sentAtMs <= 0) return '';
  final DateTime time = DateTime.fromMillisecondsSinceEpoch(sentAtMs);
  if (time.year > 9999) return '';
  final DateTime ref = now ?? DateTime.now();
  final DateTime todayStart = DateTime(ref.year, ref.month, ref.day);
  final DateTime msgDay = DateTime(time.year, time.month, time.day);
  final int dayDiff = todayStart.difference(msgDay).inDays;

  String two(int n) => n.toString().padLeft(2, '0');
  if (dayDiff == 0) {
    if (time.hour < 5) {
      return '凌晨${time.hour}:${two(time.minute)}';
    }
    return '${two(time.hour)}:${two(time.minute)}';
  }
  if (dayDiff == 1) return '昨天';
  if (dayDiff > 1 && dayDiff < 7) {
    const List<String> weekdays = <String>[
      '周一',
      '周二',
      '周三',
      '周四',
      '周五',
      '周六',
      '周日',
    ];
    return weekdays[time.weekday - 1];
  }
  if (time.year == ref.year) {
    return '${time.month}月${time.day}日';
  }
  return '${time.year}/${time.month}/${time.day}';
}

/// Summary row view-model for a single character on the `Luna` messages tab.
@immutable
class LunaRoleListEntry {
  const LunaRoleListEntry({
    required this.card,
    required this.displayName,
    required this.preview,
    required this.hasDraft,
    required this.lastMessageAtMs,
    required this.conversationSeq,
    required this.isPinned,
    required this.hasMessages,
  });

  final CharacterCardDto card;
  final String displayName;
  final String preview;
  final bool hasDraft;
  final int? lastMessageAtMs;
  final int conversationSeq;
  final bool isPinned;
  final bool hasMessages;
}

/// Extensible action entry for the top-right `+` Liquid Glass dropdown island
/// on the `Luna` tab.
@immutable
class LunaHomePlusAction {
  const LunaHomePlusAction({
    required this.id,
    required this.label,
    required this.icon,
    required this.onSelected,
    this.dismissOnTap = true,
  });

  final String id;
  final String label;
  final Widget Function(Color color) icon;
  final VoidCallback onSelected;
  final bool dismissOnTap;
}

enum _RoleMenuAction { togglePin, clearChat, deleteRole }

/// Tab 1 (`Luna`): WeChat-style character message list sorted by pinned first,
/// then most recent message time descending.
class LunaChatListScreen extends StatefulWidget {
  const LunaChatListScreen({
    super.key,
    required this.conversations,
    required this.messagesByConversation,
    required this.draftPreviewFor,
    required this.onOpenRole,
    required this.onCreateRole,
    required this.onTogglePinRole,
    required this.onClearRoleChat,
    required this.onDeleteRole,
    this.extraPlusActions = const <LunaHomePlusAction>[],
  });

  final List<LunaConversationSummary> conversations;
  final Map<String, List<LunaChatMessage>> messagesByConversation;
  final String? Function(String cardId) draftPreviewFor;
  final ValueChanged<String> onOpenRole;
  final VoidCallback onCreateRole;
  final ValueChanged<String> onTogglePinRole;
  final Future<void> Function(String cardId) onClearRoleChat;
  final Future<void> Function(String cardId) onDeleteRole;
  final List<LunaHomePlusAction> extraPlusActions;

  static const Key screenKey = Key('luna_chat_list_screen');
  static const Key plusButtonKey = Key('luna_home_plus_button');
  static const Key plusMenuKey = Key('luna_home_plus_menu');
  static const Key roleMenuKey = Key('luna_role_context_menu');
  static Key roleTileKey(String cardId) => ValueKey<String>('luna_role_tile_$cardId');

  @override
  State<LunaChatListScreen> createState() => _LunaChatListScreenState();
}

class _LunaChatListScreenState extends State<LunaChatListScreen> {
  final ScrollController _scrollController = ScrollController();

  @override
  void dispose() {
    _scrollController.dispose();
    super.dispose();
  }

  List<LunaRoleListEntry> _buildEntries(PersonaLibraryDto library) {
    final String defaultId = LunaRustBridge.defaultCharacterCardId;
    final Map<String, LunaConversationSummary> convByCard = {};
    for (final conv in widget.conversations) {
      final String cid = conv.characterCardIdOr(defaultId);
      convByCard.putIfAbsent(cid, () => conv);
    }

    final List<({LunaRoleListEntry entry, int cardIndex})> items = [];
    for (int i = 0; i < library.cards.length; i++) {
      final CharacterCardDto card = library.cards[i];
      final LunaConversationSummary? conv = convByCard[card.id];
      final List<LunaChatMessage> rawMsgs = conv == null
          ? const <LunaChatMessage>[]
          : (widget.messagesByConversation[conv.id] ??
                const <LunaChatMessage>[]);
      final List<LunaChatMessage> visible = rawMsgs
          .where((m) => !m.replyDeferred)
          .toList(growable: false);
      final LunaChatMessage? lastMsg = visible.isEmpty ? null : visible.last;
      int? lastTime;
      for (final m in visible.reversed) {
        if (m.sentAtMs != null && m.sentAtMs! > 0) {
          lastTime = m.sentAtMs;
          break;
        }
      }
      final String? draft = widget.draftPreviewFor(card.id)?.trim();
      final bool hasDraft = draft != null && draft.isNotEmpty;
      final String preview = hasDraft
          ? draft.replaceAll('\n', ' ')
          : _previewForMessage(lastMsg, fallbackDescription: card.description);
      final int seq = conv == null
          ? 0
          : (int.tryParse(conv.id.split('_').last) ?? 0);

      items.add((
        cardIndex: i,
        entry: LunaRoleListEntry(
          card: card,
          displayName: LunaRustBridge.displayNameFor(card.id),
          preview: preview,
          hasDraft: hasDraft,
          lastMessageAtMs: lastTime,
          conversationSeq: seq,
          isPinned: conv?.isPinned == true,
          hasMessages: visible.isNotEmpty,
        ),
      ));
    }

    items.sort((a, b) {
      if (a.entry.isPinned != b.entry.isPinned) {
        return a.entry.isPinned ? -1 : 1;
      }
      final int? ta = a.entry.lastMessageAtMs;
      final int? tb = b.entry.lastMessageAtMs;
      if (ta != null && tb != null && ta != tb) return tb.compareTo(ta);
      if (ta != null && tb == null) return -1;
      if (ta == null && tb != null) return 1;
      if (a.entry.hasMessages != b.entry.hasMessages) {
        return a.entry.hasMessages ? -1 : 1;
      }
      if (a.entry.conversationSeq != b.entry.conversationSeq) {
        return b.entry.conversationSeq.compareTo(a.entry.conversationSeq);
      }
      if (a.entry.card.isDefault != b.entry.card.isDefault) {
        return a.entry.card.isDefault ? -1 : 1;
      }
      return a.cardIndex.compareTo(b.cardIndex);
    });

    return [for (final item in items) item.entry];
  }

  static String _previewForMessage(
    LunaChatMessage? message, {
    required String fallbackDescription,
  }) {
    if (message == null) {
      final String desc = fallbackDescription.trim();
      return desc.isNotEmpty ? desc : '轻触开始聊天';
    }
    if (message.isRecalled) {
      return '对方撤回了一条消息';
    }
    final String cleanText = (message.isUser
            ? message.text
            : LunaDirectiveSanitizer.sanitizeAssistantVisibleText(message.text))
        .replaceAll(RegExp(r'\s+'), ' ')
        .trim();
    if (cleanText.isNotEmpty) return cleanText;
    if (message.hasPhotos) return '[图片]';
    return '轻触开始聊天';
  }

  List<LunaFluidMenuAction<LunaHomePlusAction>> _buildPlusMenuActions(
    BuildContext _,
  ) {
    final List<LunaHomePlusAction> allActions = <LunaHomePlusAction>[
      LunaHomePlusAction(
        id: 'add_role',
        label: '添加角色',
        icon: (color) => LunaGlyph.addPerson(size: 18.5, color: color),
        onSelected: widget.onCreateRole,
      ),
      LunaHomePlusAction(
        id: 'start_group_chat',
        label: '发起群聊',
        icon: (color) => LunaGlyph.groupChat(size: 18.5, color: color),
        onSelected: () {},
        dismissOnTap: false,
      ),
      ...widget.extraPlusActions,
    ];
    return <LunaFluidMenuAction<LunaHomePlusAction>>[
      for (final action in allActions)
        LunaFluidMenuAction<LunaHomePlusAction>(
          value: action,
          label: action.label,
          icon: action.icon,
          dismissOnTap: action.dismissOnTap,
        ),
    ];
  }

  Future<void> _openRoleContextMenu(
    BuildContext tileContext,
    LunaRoleListEntry entry,
  ) async {
    final RenderObject? box = tileContext.findRenderObject();
    if (box is! RenderBox || !box.hasSize) return;
    final Rect anchor = box.localToGlobal(Offset.zero) & box.size;
    HapticFeedback.mediumImpact();

    final _RoleMenuAction? chosen =
        await showLunaFluidContextMenu<_RoleMenuAction>(
          tileContext,
          anchor: anchor,
          menuKey: LunaChatListScreen.roleMenuKey,
          actions: <LunaFluidMenuAction<_RoleMenuAction>>[
            LunaFluidMenuAction<_RoleMenuAction>(
              value: _RoleMenuAction.togglePin,
              label: entry.isPinned ? '取消置顶' : '置顶聊天',
              icon: (color) => LunaGlyph.pin(size: 17.5, color: color),
            ),
            LunaFluidMenuAction<_RoleMenuAction>(
              value: _RoleMenuAction.clearChat,
              label: '清空聊天记录',
              icon: (color) => LunaGlyph.archive(size: 17.5, color: color),
              destructive: true,
            ),
            if (!entry.card.isDefault)
              LunaFluidMenuAction<_RoleMenuAction>(
                value: _RoleMenuAction.deleteRole,
                label: '删除角色',
                icon: (color) => LunaGlyph.trash(size: 17.5, color: color),
                destructive: true,
              ),
          ],
        );
    if (!mounted || chosen == null) return;

    switch (chosen) {
      case _RoleMenuAction.togglePin:
        widget.onTogglePinRole(entry.card.id);
      case _RoleMenuAction.clearChat:
        final bool confirmed = await showLunaDestructiveConfirmation(
          context,
          title: '清空「${entry.displayName}」的聊天记录？',
          message: '将清空与该角色的聊天消息与本地图片，人设、模型和记忆会保留。',
          confirmLabel: '清空',
        );
        if (confirmed && mounted) {
          await widget.onClearRoleChat(entry.card.id);
        }
      case _RoleMenuAction.deleteRole:
        final bool confirmed = await showLunaDestructiveConfirmation(
          context,
          title: '删除「${entry.displayName}」？',
          message: '将永久删除该角色卡、聊天记录、模型配置与记忆。',
          confirmLabel: '删除',
        );
        if (confirmed && mounted) {
          await widget.onDeleteRole(entry.card.id);
        }
    }
  }

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safe = MediaQuery.paddingOf(context);
    final double bottomInset = LunaFloatingNavigationDock.insetOf(context);

    return Scaffold(
      key: LunaChatListScreen.screenKey,
      backgroundColor: Colors.transparent,
      body: LunaPageBackdrop(
        isChat: true,
        adaptiveGlass: true,
        child: ValueListenableBuilder<PersonaLibraryDto>(
          valueListenable: LunaRustBridge.personaLibrary,
          builder: (context, library, _) {
            return ValueListenableBuilder<AppearanceConfigDto>(
              valueListenable: LunaRustBridge.appearanceConfig,
              builder: (context, appearance, _) {
                final List<LunaRoleListEntry> entries = _buildEntries(library);
                final Color pageInk = LunaBackdropStyle.pageForegroundOf(
                  context,
                );
                final bool isLight =
                    LunaBackdropStyle.glassToneOf(context) ==
                    LunaGlassTone.light;
                final Color accent = Color(appearance.accentColor);
                final double dockMargin =
                    LunaFloatingNavigationDock.bottomMarginOf(context);

                return Stack(
                  fit: StackFit.expand,
                  children: <Widget>[
                    // Scrollable WeChat-style character message list with
                    // chat-identical GPU progressive top/bottom blur & fade
                    Positioned.fill(
                      child: LunaSoftScrollEdges(
                        topCrispOffset: 108.0,
                        bottomBarHeight: LunaFloatingNavigationDock.barHeight,
                        bottomBarMargin: dockMargin,
                        hasWallpaper: appearance.chatBgImagePath.isNotEmpty,
                        child: LiquidGlassTransformScope(
                          repaint: _scrollController,
                          child: CustomScrollView(
                            controller: _scrollController,
                            physics: const BouncingScrollPhysics(
                              parent: AlwaysScrollableScrollPhysics(),
                            ),
                            slivers: <Widget>[
                              SliverPadding(
                                padding: EdgeInsets.only(
                                  top: safe.top + 76.0,
                                  bottom: bottomInset,
                                ),
                                sliver: SliverList(
                                  delegate: SliverChildBuilderDelegate(
                                    (context, index) {
                                      final LunaRoleListEntry entry =
                                          entries[index];
                                      return _LunaRoleListRow(
                                        key: LunaChatListScreen.roleTileKey(
                                          entry.card.id,
                                        ),
                                        index: index,
                                        entry: entry,
                                        ink: pageInk,
                                        accent: accent,
                                        isLight: isLight,
                                        showDivider: index < entries.length - 1,
                                        onTap: () {
                                          HapticFeedback.selectionClick();
                                          widget.onOpenRole(entry.card.id);
                                        },
                                        onLongPress: (tileCtx) =>
                                            _openRoleContextMenu(
                                              tileCtx,
                                              entry,
                                            ),
                                      );
                                    },
                                    childCount: entries.length,
                                    findChildIndexCallback: (Key key) {
                                      if (key is! ValueKey<String>) return null;
                                      const prefix = 'luna_role_tile_';
                                      if (!key.value.startsWith(prefix)) {
                                        return null;
                                      }
                                      final String id = key.value.substring(
                                        prefix.length,
                                      );
                                      final int idx = entries.indexWhere(
                                        (e) => e.card.id == id,
                                      );
                                      return idx == -1 ? null : idx;
                                    },
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),

                    // Top bar: left Luna wordmark, right `+` circle glass button ONLY
                    Positioned(
                      left: 17.0 + safe.left,
                      right: 16.0 + safe.right,
                      top: safe.top + 10.0,
                      height: 46.0,
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.center,
                        children: <Widget>[
                          LunaGlyph.wordmark(height: 25.5, color: pageInk),
                          const Spacer(),
                          LunaLiquidDropletButton<LunaHomePlusAction>(
                            buttonKey: LunaChatListScreen.plusButtonKey,
                            menuKey: LunaChatListScreen.plusMenuKey,
                            size: 44.0,
                            menuWidth: 168.0,
                            rimIntensity: 0.70,
                            rimAngleRad: 0.48,
                            rotateIconOnOpen: true,
                            semanticsLabel: '添加角色与更多操作',
                            iconBuilder: (_, color) =>
                                LunaGlyph.plus(size: 19.0, color: color),
                            actionsBuilder: _buildPlusMenuActions,
                            onSelected: (action) => action.onSelected(),
                          ),
                        ],
                      ),
                    ),
                  ],
                );
              },
            );
          },
        ),
      ),
    );
  }
}

class _LunaRoleListRow extends StatefulWidget {
  const _LunaRoleListRow({
    super.key,
    required this.index,
    required this.entry,
    required this.ink,
    required this.accent,
    required this.isLight,
    required this.showDivider,
    required this.onTap,
    required this.onLongPress,
  });

  final int index;
  final LunaRoleListEntry entry;
  final Color ink;
  final Color accent;
  final bool isLight;
  final bool showDivider;
  final VoidCallback onTap;
  final ValueChanged<BuildContext> onLongPress;

  @override
  State<_LunaRoleListRow> createState() => _LunaRoleListRowState();
}

class _LunaRoleListRowState extends State<_LunaRoleListRow>
    with SingleTickerProviderStateMixin {
  static const SpringDescription _reorderSpring = SpringDescription(
    mass: 1.0,
    stiffness: 240.0,
    damping: 26.5,
  );
  static const double _defaultRowExtent = 74.6;

  late final LunaSpringValue _slideY = LunaSpringValue(this, 0.0, rest: 0.25);

  @override
  void didUpdateWidget(covariant _LunaRoleListRow oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.index != widget.index) {
      final RenderObject? box = context.findRenderObject();
      final double rowH = (box is RenderBox && box.hasSize)
          ? box.size.height
          : _defaultRowExtent;
      final double deltaY = (oldWidget.index - widget.index) * rowH;
      final bool disable = MediaQuery.maybeDisableAnimationsOf(context) ?? false;
      if (disable) {
        _slideY.jumpTo(0.0);
      } else {
        final double priorVelocity = _slideY.velocity;
        _slideY.jumpTo(_slideY.value + deltaY);
        _slideY.springTo(0.0, _reorderSpring, initialVelocity: priorVelocity);
      }
    }
  }

  @override
  void dispose() {
    _slideY.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final LunaRoleListEntry entry = widget.entry;
    final Color ink = widget.ink;
    final Color accent = widget.accent;
    final bool isLight = widget.isLight;
    final String timeLabel = formatLunaChatListTime(entry.lastMessageAtMs);
    final Color pinnedBg = entry.isPinned
        ? ink.withValues(alpha: isLight ? 0.045 : 0.055)
        : Colors.transparent;
    final Color secondaryInk = ink.withValues(alpha: isLight ? 0.56 : 0.54);
    final Color timeInk = ink.withValues(alpha: isLight ? 0.46 : 0.44);
    final Color dividerColor = ink.withValues(alpha: isLight ? 0.085 : 0.09);

    return AnimatedBuilder(
      animation: _slideY,
      builder: (context, child) => Transform.translate(
        offset: Offset(0.0, _slideY.value),
        child: child,
      ),
      child: LunaElasticPress(
        pressedScale: 0.988,
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 280),
          curve: Curves.easeOutCubic,
          color: pinnedBg,
          child: Material(
            type: MaterialType.transparency,
            child: Builder(
              builder: (tileContext) => InkWell(
                onTap: widget.onTap,
                onLongPress: () => widget.onLongPress(tileContext),
                splashColor: ink.withValues(alpha: 0.08),
                highlightColor: ink.withValues(alpha: 0.05),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    Padding(
                      padding: const EdgeInsets.fromLTRB(
                        16.0,
                        12.0,
                        16.0,
                        12.0,
                      ),
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.center,
                        children: <Widget>[
                          LunaCharacterAvatar(
                            cardId: entry.card.id,
                            displayName: entry.displayName,
                            avatarPath: entry.card.avatarPath,
                            size: 50.0,
                          ),
                          const SizedBox(width: 13.0),
                          Expanded(
                            child: Column(
                              mainAxisSize: MainAxisSize.min,
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: <Widget>[
                                Row(
                                  crossAxisAlignment:
                                      CrossAxisAlignment.baseline,
                                  textBaseline: TextBaseline.alphabetic,
                                  children: <Widget>[
                                    Expanded(
                                      child: Text(
                                        entry.displayName,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(
                                          color: ink,
                                          fontSize: 16.2,
                                          fontWeight: FontWeight.w600,
                                          height: 1.25,
                                        ),
                                      ),
                                    ),
                                    if (timeLabel.isNotEmpty) ...[
                                      const SizedBox(width: 8.0),
                                      Text(
                                        timeLabel,
                                        maxLines: 1,
                                        softWrap: false,
                                        style: TextStyle(
                                          color: timeInk,
                                          fontSize: 12.0,
                                          fontWeight: FontWeight.w400,
                                          height: 1.2,
                                        ),
                                      ),
                                    ],
                                  ],
                                ),
                                const SizedBox(height: 5.0),
                                Row(
                                  children: <Widget>[
                                    if (entry.hasDraft)
                                      Text(
                                        '[草稿] ',
                                        style: TextStyle(
                                          color:
                                              isLight &&
                                                  LunaColors.isLight(accent)
                                              ? const Color(0xFFB33857)
                                              : accent,
                                          fontSize: 13.5,
                                          fontWeight: FontWeight.w600,
                                          height: 1.25,
                                        ),
                                      ),
                                    Expanded(
                                      child: Text(
                                        entry.preview,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(
                                          color: secondaryInk,
                                          fontSize: 13.5,
                                          height: 1.25,
                                        ),
                                      ),
                                    ),
                                    AnimatedOpacity(
                                      opacity: entry.isPinned ? 1.0 : 0.0,
                                      duration: const Duration(
                                        milliseconds: 220,
                                      ),
                                      curve: Curves.easeOutCubic,
                                      child: AnimatedScale(
                                        scale: entry.isPinned ? 1.0 : 0.65,
                                        duration: const Duration(
                                          milliseconds: 240,
                                        ),
                                        curve: Curves.easeOutBack,
                                        child: Padding(
                                          padding: const EdgeInsets.only(
                                            left: 8.0,
                                          ),
                                          child: LunaGlyph.pin(
                                            size: 12.5,
                                            color: timeInk,
                                          ),
                                        ),
                                      ),
                                    ),
                                  ],
                                ),
                              ],
                            ),
                          ),
                        ],
                      ),
                    ),
                    Padding(
                      padding: const EdgeInsets.only(left: 79.0),
                      child: AnimatedOpacity(
                        opacity: widget.showDivider ? 1.0 : 0.0,
                        duration: const Duration(milliseconds: 200),
                        child: Divider(
                          height: 0.6,
                          thickness: 0.6,
                          color: dividerColor,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
