import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/luna_group_details_screen.dart';
import 'package:luna/screens/role_settings_screen.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/services/luna_group_chats.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/rust_bridge/luna_group_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart' show PersonaLibraryDto;
import 'package:luna/src/rust/api/stickers.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_composer_drawer.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_group_mention_controller.dart';
import 'package:luna/widgets/luna_group_mention_picker.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_top_status_pill.dart';

class LunaGroupChatScreen extends StatefulWidget {
  const LunaGroupChatScreen({
    super.key,
    required this.details,
    required this.groups,
    this.privateChatRoute,
  });

  final GroupDetailsDto details;
  final LunaGroupChats groups;
  final Route<void> Function(String)? privateChatRoute;

  static const screenKey = Key('luna_group_chat_screen');
  static const detailsKey = Key('luna_group_chat_details');
  static const titleKey = Key('luna_group_chat_title');
  static const catchUpKey = Key('luna_group_chat_catch_up');

  @override
  State<LunaGroupChatScreen> createState() => _LunaGroupChatScreenState();
}

class _LunaGroupChatScreenState extends State<LunaGroupChatScreen>
    with
        SingleTickerProviderStateMixin,
        LunaComposerLayout<LunaGroupChatScreen>,
        WidgetsBindingObserver {
  final _composer = LunaGroupMentionController();
  final _feed = LunaGroupFeedController();
  final _totalComposerHeight = ValueNotifier(56.0);
  final _query = ValueNotifier<LunaMentionQuery?>(null);
  bool _picking = false;
  bool _visible = false;
  bool _leaving = false;
  bool _loadingFailed = false;
  double _mentionHeight = 0;
  LunaMentionQuery? _dismissedQuery;

  String get _id => widget.details.group.groupId;
  String get _scope => LunaComposerDrafts.groupScope(_id);
  LunaGroupChats get _groups => widget.groups;
  LunaComposerDrafts get _drafts => _groups.drafts;
  LunaComposerDraft? get _draft => _drafts[_scope];
  List<LunaPickedPhoto> get _photos => _draft?.photos ?? const [];
  bool get _ready => _groups.isReady(_id);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    final draft = _draft;
    _composer.restore(draft?.text ?? '', draft?.mentions ?? const []);
    _composer.addListener(_updateQuery);
    composerFocus.addListener(_updateQuery);
    inputBarVisibleHeight.addListener(_updateComposerHeight);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) unawaited(_open());
    });
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    ModalRoute.isCurrentOf(context);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _updateVisibility();
    });
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) =>
      _updateVisibility();

  void _updateVisibility() {
    final state = WidgetsBinding.instance.lifecycleState;
    final visible =
        !_leaving &&
        ModalRoute.isCurrentOf(context) == true &&
        (state == null || state == AppLifecycleState.resumed);
    if (_visible == visible) return;
    _visible = visible;
    _groups.setVisible(_id, visible);
    _updateQuery();
  }

  Future<void> _open() async {
    try {
      await _groups.open(
        _id,
        onImageFailure: (message) {
          if (mounted && _visible) {
            showLunaToast(context, message, isError: true);
          }
        },
      );
      if (!mounted) return;
      if (_loadingFailed) setState(() => _loadingFailed = false);
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      if (mounted) setState(() => _loadingFailed = true);
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _composer.dispose();
    _feed.dispose();
    _query.dispose();
    composerFocus.removeListener(_updateQuery);
    inputBarVisibleHeight.removeListener(_updateComposerHeight);
    _totalComposerHeight.dispose();
    unawaited(_drafts.flush());
    super.dispose();
  }

  void _updateComposerHeight() {
    _totalComposerHeight.value = inputBarVisibleHeight.value + _mentionHeight;
  }

  void _updateQuery() {
    final query = _composer.query;
    if (query != null && query != _dismissedQuery) _dismissedQuery = null;
    _query.value =
        composerFocus.hasFocus && _visible && query != _dismissedQuery
        ? query
        : null;
  }

  void _closeComposer() {
    _dismissedQuery = _composer.query;
    _query.value = null;
    closeComposer();
  }

  void _focusComposer() {
    _dismissedQuery = null;
    focusComposer();
    _updateQuery();
  }

  void _saveDraft(String? quoteId, List<LunaPickedPhoto> photos) {
    _drafts.update(
      _scope,
      text: _composer.text,
      quoteId: quoteId,
      photos: photos,
      mentions: _composer.mentions,
    );
  }

  void _setQuote(String? id) {
    setState(() => _saveDraft(id, _photos));
    if (id != null) _focusComposer();
  }

  void _removePhoto(LunaPickedPhoto photo) {
    setState(
      () => _saveDraft(_draft?.quoteId, [
        for (final item in _photos)
          if (item != photo) item,
      ]),
    );
  }

  Future<void> _attachPhoto({bool capture = false}) async {
    if (!_ready || _picking) return;
    if (_photos.length == 6) {
      showLunaToast(context, '最多添加 6 张图片');
      return;
    }
    _picking = true;
    try {
      final picked = capture
          ? await LunaPhotoPicker.capturePhoto()
          : await LunaPhotoPicker.pickPhoto(requireGalleryPermission: true);
      if (!mounted || _leaving || picked == null) return;
      final staged = await _drafts.stagePhoto(picked);
      if (!mounted || _leaving) {
        await _drafts.discardStagedPhoto(staged);
        return;
      }
      setState(() => _saveDraft(_draft?.quoteId, [..._photos, staged]));
      unawaited(_drafts.flush());
      if (composerDrawer == LunaComposerDrawer.more) _closeComposer();
    } catch (error) {
      if (!mounted || _leaving) return;
      final message = switch (error) {
        PlatformException(code: 'CAMERA_PERMISSION_DENIED') => '未允许使用相机',
        PlatformException(code: 'GALLERY_PERMISSION_DENIED') => '未允许访问相册',
        PlatformException(code: 'CAMERA_UNAVAILABLE') => '相机不可用',
        _ => '暂时无法添加这张图片',
      };
      showLunaToast(context, message, isError: true);
    } finally {
      _picking = false;
    }
  }

  Future<bool> _send(LunaOutgoingMessage message) async {
    if (message.text.runes.length > 8000) {
      showLunaToast(context, '消息过长');
      return false;
    }
    final before = _composer.text;
    final mentions = _composer.mentions;
    try {
      final sent = await _groups.send(
        _id,
        message,
        mentionedCardIds: _composer.mentionedCardIds,
        isMentionAll: _composer.isMentionAll,
      );
      if (!sent) return false;
      if (!mounted) {
        if (_draft case final draft?) {
          _drafts.update(
            _scope,
            text: draft.text == before ? '' : draft.text,
            quoteId: draft.quoteId == message.replyToMessageId
                ? null
                : draft.quoteId,
            photos: [
              for (final photo in draft.photos)
                if (!message.photos.contains(photo)) photo,
            ],
            mentions: draft.text == before ? const [] : draft.mentions,
          );
          unawaited(_drafts.flush());
        }
        return true;
      }
      if (_composer.text == before &&
          listEquals(_composer.mentions, mentions)) {
        _composer.clear();
      }
      final quoteId = _draft?.quoteId;
      _saveDraft(quoteId == message.replyToMessageId ? null : quoteId, [
        for (final photo in _photos)
          if (!message.photos.contains(photo)) photo,
      ]);
      if (mounted) setState(() {});
      unawaited(_drafts.flush());
      return true;
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      if (mounted) showLunaToast(context, '消息未发送', isError: true);
      return false;
    }
  }

  Future<void> _sendSticker(StickerDto sticker) async {
    try {
      if (await _groups.send(
        _id,
        const LunaOutgoingMessage(text: ''),
        sticker: sticker,
      )) {
        HapticFeedback.lightImpact();
      }
    } catch (_) {
      LunaDiagnostics.record(LunaEvent.storageFailed);
      if (mounted) showLunaToast(context, '表情包未发送', isError: true);
    }
  }

  Future<void> _details(GroupDetailsDto details) async {
    _closeComposer();
    unawaited(_drafts.flush());
    String? jumpTo;
    final route = LunaGlassPageRoute<bool>(
      builder: (_) => LunaGroupDetailsScreen(
        details: details,
        groups: _groups,
        onOpenRole: (card) => _openRole(card, fromDetails: true),
        onSearchResult: (id) => jumpTo = id,
      ),
    );
    final deleted = await Navigator.of(context).push(route);
    await route.completed;
    if (!mounted) return;
    if (deleted == true) {
      Navigator.of(context).pop();
    } else if (jumpTo case final id?) {
      if (!_ready) await _open();
      await WidgetsBinding.instance.endOfFrame;
      if (mounted) await _feed.jumpToMessage(id);
    }
  }

  void _openRole(String cardId, {bool fromDetails = false}) {
    if (LunaRustBridge.characterCard(cardId) == null) return;
    _closeComposer();
    HapticFeedback.selectionClick();
    final navigator = Navigator.of(context);
    final privateChatRoute = widget.privateChatRoute;
    List<GroupMemberDto> members() =>
        (_groups.detailsFor(_id) ?? widget.details).members;
    final route = LunaGlassPageRoute<void>(
      builder: (_) => RoleSettingsScreen(
        cardId: cardId,
        groupActions: (
          chatRoute: privateChatRoute == null
              ? null
              : () => privateChatRoute(cardId),
          memberCount: () => members().length,
          remove: members().any((member) => member.cardId == cardId)
              ? () async {
                  await _groups.removeMembers(_id, [cardId]);
                }
              : null,
        ),
      ),
    );
    if (fromDetails) {
      navigator.pushReplacement<void, bool>(route);
    } else {
      navigator.push<void>(route);
    }
  }

  void _mentionMember(GroupMemberDto member) {
    if (!_composer.insertAtSelection(member.nickname, member.cardId)) return;
    HapticFeedback.lightImpact();
    _saveDraft(_draft?.quoteId, _photos);
    _groups.noteComposerEdit(_id);
    _focusComposer();
  }

  bool _pat(String cardId) {
    final task = _groups.pat(_id, cardId);
    if (task == null) return false;
    unawaited(
      task.catchError((Object _) {
        LunaDiagnostics.record(LunaEvent.storageFailed);
        if (mounted) showLunaToast(context, '未能拍一拍', isError: true);
      }),
    );
    return true;
  }

  void _onBack(bool didPop, Object? _) {
    if (didPop) {
      _leaving = true;
      _groups.setVisible(_id, false);
    } else {
      _closeComposer();
    }
  }

  List<GroupMemberDto>? _suggestions(
    List<GroupMemberDto> members,
    LunaMentionQuery? query,
  ) {
    if (query == null) return null;
    final needle = query.text.toLowerCase();
    if (needle.isEmpty) return members;
    final matches = members
        .where((member) => member.nickname.toLowerCase().contains(needle))
        .toList();
    return matches.isEmpty &&
            !LunaGroupMentionController.everyone.contains(needle)
        ? null
        : matches;
  }

  List<GroupMemberDto>? _cachedMembersList;
  Map<String, GroupMemberDto> _membersById = const {};
  PersonaLibraryDto? _cachedLibrary;
  Map<String, String> _avatarsByCardId = const {};
  List<LunaChatMessage>? _cachedMessages;
  Map<String, LunaChatMessage> _messagesById = const {};
  Map<String, String> _lastSpeakerNames = const {};

  Map<String, GroupMemberDto> _membersMapFor(List<GroupMemberDto> members) {
    if (identical(_cachedMembersList, members)) return _membersById;
    _cachedMembersList = members;
    return _membersById = {
      for (final member in members) member.cardId: member,
    };
  }

  Map<String, String> _avatarsMapFor(PersonaLibraryDto library) {
    if (identical(_cachedLibrary, library)) return _avatarsByCardId;
    _cachedLibrary = library;
    return _avatarsByCardId = {
      for (final card in library.cards) card.id: card.avatarPath,
    };
  }

  void _ensureMessageIndexes(List<LunaChatMessage> messages) {
    if (identical(_cachedMessages, messages)) return;
    _cachedMessages = messages;
    final byId = <String, LunaChatMessage>{};
    final names = <String, String>{};
    for (final item in messages) {
      byId[item.id] = item;
      final cardId = item.senderCardId;
      final name = item.senderName;
      if (cardId != null && name != null) {
        names[cardId] = name;
      }
    }
    _messagesById = byId;
    _lastSpeakerNames = names;
  }

  @override
  Widget build(BuildContext context) {
    return PopScope<Object?>(
      canPop: composerDrawer == LunaComposerDrawer.closed,
      onPopInvokedWithResult: _onBack,
      child: Scaffold(
        key: LunaGroupChatScreen.screenKey,
        backgroundColor: LunaThemeScope.of(context).chatBackgroundColor,
        resizeToAvoidBottomInset: false,
        body: LunaPageBackdrop(
          isChat: true,
          adaptiveGlass: true,
          child: Builder(
            builder: (context) {
              final safe = MediaQuery.viewPaddingOf(context);
              final ink = LunaBackdropStyle.glassForegroundOf(context);
              final accent = LunaThemeScope.of(context).accentColor;
              return LayoutBuilder(
                builder: (context, bounds) => Stack(
                  children: [
                    Positioned.fill(
                      child: RepaintBoundary(
                        child: GestureDetector(
                          behavior: HitTestBehavior.translucent,
                          onTap: _closeComposer,
                          child: ListenableBuilder(
                            listenable: Listenable.merge([
                              _groups,
                              LunaRustBridge.personaLibrary,
                            ]),
                            builder: (context, _) {
                              final details =
                                  _groups.detailsFor(_id) ?? widget.details;
                              final messages = _groups.messagesFor(_id);
                              final members = _membersMapFor(details.members);
                              _ensureMessageIndexes(messages);
                              final avatars = _avatarsMapFor(
                                LunaRustBridge.personaLibrary.value,
                              );
                              final quoteId = _draft?.quoteId;
                              final rawQuote = quoteId == null
                                  ? null
                                  : _messagesById[quoteId];
                              final quoteVisible =
                                  rawQuote != null &&
                                  !rawQuote.isRecalled &&
                                  !rawQuote.isSystemEvent;
                              return LunaChatFeed(
                                conversationId: _ready ? _id : null,
                                conversationEntryMessageId: _groups
                                    .lastLocalSendFor(_id),
                                messages: messages,
                                suppressNextEntranceAnimation:
                                    !_ready && messages.isNotEmpty,
                                groupSpeakerFor: (message) => (
                                  name: message.senderName ?? '群友',
                                  avatarPath:
                                      avatars[message.senderCardId] ?? '',
                                ),
                                groupUserName: details.effectiveUserName,
                                firstUnreadMessageId: _groups
                                    .entryUnreadMessageFor(_id),
                                groupController: _feed,
                                groupAvatarActionsFor: (message) {
                                  final cardId = message.senderCardId;
                                  if (cardId == null ||
                                      !avatars.containsKey(cardId)) {
                                    return null;
                                  }
                                  final member = members[cardId];
                                  return (
                                    onOpen: () => _openRole(cardId),
                                    onMention: member == null
                                        ? null
                                        : () => _mentionMember(member),
                                    onPat: member == null
                                        ? null
                                        : () => _pat(cardId),
                                  );
                                },
                                groupReactionNameFor: (id) =>
                                    members[id]?.nickname ??
                                    _lastSpeakerNames[id] ??
                                    LunaRustBridge.characterCard(id)
                                        ?.displayName ??
                                    '群友',
                                inputBarHeightListenable: _totalComposerHeight,
                                drawerHeightListenable: drawerHeight,
                                replyPreviewVisible: quoteVisible,
                                onReply: _setQuote,
                              );
                            },
                          ),
                        ),
                      ),
                    ),
                    if (_loadingFailed)
                      Center(
                        child: LunaSurface(
                          borderRadius: prism.AppCorner.xl,
                          level: prism.SurfaceLevel.floatingOf(
                            prism.Theme.of(context).colorScheme,
                          ),
                          borderSide: LunaSurface.floatingBorderSideOf(
                            context,
                            alwaysOnPureBlack: true,
                          ),
                          shadows: LunaSurface.floatingShadowsOf(context),
                          onTap: _open,
                          semanticsLabel: '重新加载群聊',
                          padding: const EdgeInsets.all(14),
                          child: LunaGlyph.refresh(color: ink),
                        ),
                      ),
                    Positioned(
                      left: 0,
                      right: 0,
                      bottom: 0,
                      child: LunaKeyboardAwareInputBarSlot(
                        drawerHeight: drawerHeight,
                        panelLayoutHeight: panelLayoutHeight,
                        panel: IgnorePointer(
                          ignoring: !composerDrawer.isPanel,
                          child: ExcludeSemantics(
                            excluding: !composerDrawer.isPanel,
                            child: LunaComposerPanel(
                              drawer: visiblePanel,
                              onAlbum: _attachPhoto,
                              onCamera: () => _attachPhoto(capture: true),
                              onManageStickers: openStickerLibrary,
                              onSticker: _sendSticker,
                            ),
                          ),
                        ),
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            ListenableBuilder(
                              listenable: Listenable.merge([
                                _groups,
                                _query,
                                inputBarVisibleHeight,
                                drawerHeight,
                              ]),
                              builder: (context, _) {
                                final details =
                                    _groups.detailsFor(_id) ?? widget.details;
                                final ime = MediaQuery.viewInsetsOf(context)
                                    .bottom;
                                final query = _query.value;
                                final remaining =
                                    bounds.maxHeight -
                                    safe.top -
                                    64 -
                                    lunaComposerBottomSpacing(
                                      safe.bottom,
                                      ime,
                                      drawerHeight.value,
                                    ) -
                                    inputBarVisibleHeight.value;
                                return LunaGroupMentionPicker(
                                  members: _suggestions(details.members, query),
                                  maxHeight: math.min(
                                    246,
                                    math.max(0, remaining),
                                  ),
                                  onPick: (member) {
                                    if (query != null &&
                                        _composer.insertMention(
                                          query,
                                          member?.nickname ??
                                              LunaGroupMentionController
                                                  .everyone,
                                          member?.cardId,
                                        )) {
                                      _saveDraft(_draft?.quoteId, _photos);
                                      _groups.noteComposerEdit(_id);
                                      focusComposer();
                                    }
                                  },
                                  onHeightChanged: (height) {
                                    _mentionHeight = height;
                                    _updateComposerHeight();
                                  },
                                );
                              },
                            ),
                            ListenableBuilder(
                              listenable: _groups,
                              builder: (context, _) {
                                final details =
                                    _groups.detailsFor(_id) ?? widget.details;
                                final messages = _groups.messagesFor(_id);
                                _ensureMessageIndexes(messages);
                                final quoteId = _draft?.quoteId;
                                final rawQuote = quoteId == null
                                    ? null
                                    : _messagesById[quoteId];
                                final source =
                                    rawQuote != null &&
                                        !rawQuote.isRecalled &&
                                        !rawQuote.isSystemEvent
                                    ? rawQuote
                                    : null;
                                final quote = source?.isUser == true
                                    ? source!.copyWith(
                                        senderName: details.effectiveUserName,
                                      )
                                    : source;
                                return LiquidGlassInputBar(
                                  key: ValueKey(_id),
                                  controller: _composer,
                                  focusNode: composerFocus,
                                  inputFormatters: [_composer.backspaceFormatter],
                                  onChanged: (_) {
                                    _saveDraft(_draft?.quoteId, _photos);
                                    _groups.noteComposerEdit(_id);
                                  },
                                  onSubmit: _ready ? _send : null,
                                  closeComposer: _closeComposer,
                                  onVoice: !_ready
                                      ? null
                                      : (text, bytes) async {
                                          final quote = _draft?.quoteId;
                                          final sent = await _groups.send(
                                            _id,
                                            LunaOutgoingMessage(
                                              text: text,
                                              replyToMessageId: quote,
                                            ),
                                            voice: bytes,
                                          );
                                          if (mounted &&
                                              sent &&
                                              quote != null &&
                                              _draft?.quoteId == quote) {
                                            setState(
                                              () => _saveDraft(null, _photos),
                                            );
                                          }
                                          return sent;
                                        },
                                  onMore: toggleMore,
                                  onStickers: toggleStickers,
                                  onComposerTap: _focusComposer,
                                  moreOpen:
                                      composerDrawer == LunaComposerDrawer.more,
                                  stickersOpen:
                                      composerDrawer ==
                                      LunaComposerDrawer.stickers,
                                  photos: _photos,
                                  onRemovePhoto: _removePhoto,
                                  onClearDraft: () {
                                    _composer.clear();
                                    setState(() => _saveDraft(null, const []));
                                  },
                                  replySource: quote,
                                  onCancelReply: () => _setQuote(null),
                                  onVisibleHeightChanged: updateInputBarHeight,
                                );
                              },
                            ),
                          ],
                        ),
                      ),
                    ),
                    ListenableBuilder(
                      listenable: Listenable.merge([
                        _feed,
                        _query,
                        _totalComposerHeight,
                        drawerHeight,
                      ]),
                      builder: (context, _) {
                        final ime = MediaQuery.viewInsetsOf(context).bottom;
                        final unread = _feed.value;
                        final bool isStandard =
                            LunaThemeScope.surfaceStyleOf(context) ==
                            LunaSurfaceStyle.standard;
                        final prism.ColorScheme scheme = prism.Theme.of(context)
                            .colorScheme;
                        final Color color = unread.mentionsUser
                            ? (isStandard
                                  ? scheme.onPrimaryContainer
                                  : LunaColors.accentOnGlass(context, accent))
                            : (isStandard ? scheme.onSurface : ink);
                        final label = unread.mentionsUser
                            ? '有人@我'
                            : '${unread.count} 条新消息';
                        final Widget pillContent = Row(
                          mainAxisSize: MainAxisSize.min,
                          spacing: 7,
                          children: [
                            LunaGlyph.downArrow(size: 13, color: color),
                            Text(
                              label,
                              style: TextStyle(
                                color: color,
                                fontSize: 13,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                          ],
                        );
                        return Positioned(
                          right: safe.right + 18,
                          bottom:
                              lunaComposerBottomSpacing(
                                safe.bottom,
                                ime,
                                drawerHeight.value,
                              ) +
                              _totalComposerHeight.value +
                              8,
                          child: LunaGlassReveal(
                            child: unread.count == 0 || _query.value != null
                                ? null
                                : (isStandard
                                      ? Semantics(
                                          button: true,
                                          label: label,
                                          child: DecoratedBox(
                                            decoration: ShapeDecoration(
                                              shape: prism.AppShape.full,
                                              shadows:
                                                  LunaSurface.floatingShadowsOf(
                                                    context,
                                                  ),
                                            ),
                                            child: prism.PressSurface(
                                              key: LunaGroupChatScreen
                                                  .catchUpKey,
                                              fill: unread.mentionsUser
                                                  ? scheme.primaryContainer
                                                  : LunaSurface.floatingFillOf(
                                                      context,
                                                    ),
                                              shape: prism.AppShape.full,
                                              side: unread.mentionsUser
                                                  ? BorderSide.none
                                                  : LunaSurface.floatingBorderSideOf(
                                                      context,
                                                      alwaysOnPureBlack: true,
                                                    ),
                                              padding:
                                                  const EdgeInsets.symmetric(
                                                    horizontal: 13,
                                                    vertical: 9,
                                                  ),
                                              onPressed: () {
                                                HapticFeedback.selectionClick();
                                                _closeComposer();
                                                _feed.jumpToLatest();
                                              },
                                              child: pillContent,
                                            ),
                                          ),
                                        )
                                      : LiquidGlassCard(
                                          key: LunaGroupChatScreen.catchUpKey,
                                          semanticsLabel: label,
                                          interactive: true,
                                          onTap: () {
                                            _closeComposer();
                                            _feed.jumpToLatest();
                                          },
                                          overlayStyle:
                                              LiquidGlassOverlayStyle.frosted,
                                          borderRadius: 99,
                                          padding: const EdgeInsets.symmetric(
                                            horizontal: 12,
                                            vertical: 9,
                                          ),
                                          child: pillContent,
                                        )),
                          ),
                        );
                      },
                    ),
                    Positioned(
                      left: safe.left + 16,
                      top: safe.top + 10,
                      child: LiquidGlassCircleButton(
                        size: 46,
                        rimIntensity: .72,
                        bodyAlpha: .36,
                        motion: LiquidButtonMotion.dropletSquish,
                        semanticsLabel: '返回',
                        onTap: () {
                          _closeComposer();
                          Navigator.of(context).pop();
                        },
                        child: LunaGlyph.backArrow(color: ink),
                      ),
                    ),
                    Positioned(
                      left: 72 + safe.left,
                      right: 72 + safe.right,
                      top: safe.top + 10,
                      child: Center(
                        child: ListenableBuilder(
                          listenable: _groups,
                          builder: (context, _) {
                            final details =
                                _groups.detailsFor(_id) ?? widget.details;
                            final typingText = _groups.typingTextFor(_id);
                            return LayoutBuilder(
                              builder: (_, pill) {
                                final maxWidth = math.min(236.0, pill.maxWidth);
                                return LunaTopStatusLiquidPill(
                                  key: LunaGroupChatScreen.titleKey,
                                  displayName: details.group.name,
                                  isTyping: typingText != null,
                                  typingText: typingText,
                                  accentColor: accent,
                                  height: 46.0,
                                  minWidth: math.min(96.0, maxWidth),
                                  maxWidth: maxWidth,
                                );
                              },
                            );
                          },
                        ),
                      ),
                    ),
                    Positioned(
                      right: safe.right + 16,
                      top: safe.top + 10,
                      child: LiquidGlassCircleButton(
                        key: LunaGroupChatScreen.detailsKey,
                        size: 46,
                        rimIntensity: .72,
                        bodyAlpha: .36,
                        motion: LiquidButtonMotion.composeJelly,
                        semanticsLabel: '群详情',
                        onTap: () => _details(
                          _groups.detailsFor(_id) ?? widget.details,
                        ),
                        child: LunaGlyph.groupChat(size: 22, color: ink),
                      ),
                    ),
                  ],
                ),
              );
            },
          ),
        ),
      ),
    );
  }
}
