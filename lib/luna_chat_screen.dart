import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:luna/models/luna_chat_models.dart';
import 'package:luna/screens/role_settings_screen.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/provider_config.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_input_bar.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_page_route.dart';
import 'package:luna/widgets/luna_top_status_pill.dart';

import 'luna_chat_engine.dart';

class LunaChatScreen extends StatefulWidget {
  const LunaChatScreen({super.key, required this.cardId, required this.engine});

  final String cardId;
  final LunaChatEngine engine;

  static const Key screenKey = Key('luna_chat_screen');
  static const Key backButtonKey = Key('luna_chat_back_button');
  static const Key topCenterCapsuleKey = Key('luna_top_center_capsule');
  static const Key settingsButtonKey = Key('luna_chat_settings_button');

  @override
  State<LunaChatScreen> createState() => _LunaChatScreenState();
}

typedef _ChatFeedView = ({
  String? conversationId,
  String? entryMessageId,
  List<LunaChatMessage> messages,
  String? recallId,
  bool restored,
});

class _LunaChatScreenState extends State<LunaChatScreen> {
  static const double _topButtonSize = 46.0;
  static const double _topHorizontalInset = 16.0;
  static const double _topVerticalOffset = 10.0;

  final GlobalKey<LiquidGlassInputBarState> _inputBarKey =
      GlobalKey<LiquidGlassInputBarState>();
  final TextEditingController _composerController = TextEditingController();
  final ValueNotifier<double> _inputBarVisibleHeight = ValueNotifier<double>(
    56.0,
  );

  late final ValueNotifier<_ChatFeedView> _feedView;
  LunaChatMessage? _renderedReplySource;
  bool _renderedCanSend = false;
  List<LunaPickedPhoto> _renderedPhotos = const [];
  String? _composerScope;
  bool _editedBeforeRestore = false;
  bool _isPhotoMenuOpen = false;
  bool _leftChat = false;

  LunaComposerDrafts get _composerDrafts => widget.engine.composerDrafts;
  LunaComposerDraft? get _composerDraft =>
      _composerScope == null ? null : _composerDrafts[_composerScope!];
  List<LunaPickedPhoto> get _composerPhotos =>
      _composerDraft?.photos ?? const <LunaPickedPhoto>[];

  @override
  void initState() {
    super.initState();
    _feedView = ValueNotifier(_currentFeed);
    widget.engine.addListener(_handleEngineChanged);
    LunaRustBridge.personaLibrary.addListener(_handlePersonaLibraryChanged);
    if (widget.engine.historyHydrated) {
      _activateComposerScope();
    }
  }

  bool? _routeCurrent;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final current = ModalRoute.isCurrentOf(context);
    if (current == _routeCurrent) return;
    final wasCovered = _routeCurrent == false;
    _routeCurrent = current;
    if (current == false) {
      widget.engine.chatRouteCovered(widget.cardId);
    } else if (wasCovered && current == true && !_leftChat) {
      widget.engine.chatRouteUncovered(widget.cardId);
    }
  }

  @override
  void dispose() {
    LunaRustBridge.personaLibrary.removeListener(_handlePersonaLibraryChanged);
    widget.engine.removeListener(_handleEngineChanged);
    if (!_leftChat) {
      widget.engine.leaveRoleChat(widget.cardId, fromDispose: true);
    }
    _composerController.dispose();
    _inputBarVisibleHeight.dispose();
    _feedView.dispose();
    super.dispose();
  }

  void _handlePersonaLibraryChanged() {
    if (!mounted) return;
    if (LunaRustBridge.characterCard(widget.cardId) == null) {
      final nav = Navigator.maybeOf(context);
      if (nav != null && nav.canPop()) {
        nav.maybePop();
      }
    }
  }

  LunaChatMessage? get _replySource =>
      widget.engine.quoteSourceFor(widget.cardId, _composerDraft?.quoteId);

  bool get _canSend =>
      widget.engine.historyHydrated && !widget.engine.historyLoadFailed;

  _ChatFeedView get _currentFeed => (
    conversationId: widget.engine.conversationForCard(widget.cardId)?.id,
    entryMessageId: widget.engine.conversationEntryMessageId,
    messages: widget.engine.visibleMessagesForCard(widget.cardId),
    recallId: widget.engine.recallPreview?.id,
    restored: widget.engine.restoredFeed,
  );

  void _handleEngineChanged() {
    if (!mounted) return;
    _feedView.value = _currentFeed;
    final previousScope = _composerScope;
    if (widget.engine.historyHydrated) {
      final String targetScope = widget.engine.composerScopeForCard(
        widget.cardId,
      );
      if (_composerScope != targetScope) {
        _activateComposerScope(
          keepText: _composerScope == null && _editedBeforeRestore,
        );
      }
    }
    if (previousScope != _composerScope ||
        !identical(_renderedReplySource, _replySource) ||
        !identical(_renderedPhotos, _composerPhotos) ||
        _renderedCanSend != _canSend) {
      setState(() {});
    }
  }

  void _activateComposerScope({bool keepText = false}) {
    final String scope = widget.engine.composerScopeForCard(widget.cardId);
    if (_composerScope == scope) return;
    unawaited(_composerDrafts.flush());
    _composerScope = scope;
    _inputBarKey.currentState?.closeMenu();
    final LunaComposerDraft? draft = _composerDraft;
    if (keepText) {
      _updateComposer(draft?.quoteId, _composerPhotos);
      unawaited(_composerDrafts.flush());
    } else {
      final String text = draft?.text ?? '';
      _composerController.value = TextEditingValue(
        text: text,
        selection: TextSelection.collapsed(offset: text.length),
      );
    }
  }

  void _updateComposer(String? quoteId, List<LunaPickedPhoto> photos) {
    if (_composerScope case final scope?) {
      _composerDrafts.update(
        scope,
        text: _composerController.text,
        quoteId: quoteId,
        photos: photos,
      );
    }
  }

  void _handleComposerTextChanged(String text) {
    if (_composerScope == null) _editedBeforeRestore = true;
    _updateComposer(_composerDraft?.quoteId, _composerPhotos);
    widget.engine.updateMergeTyping(text, cardId: widget.cardId);
  }

  void _handleInputBarHeightChanged(double height) {
    if ((_inputBarVisibleHeight.value - height).abs() > 0.5) {
      _inputBarVisibleHeight.value = height;
    }
  }

  void _dismissCanvasFocusAndMenu() {
    FocusManager.instance.primaryFocus?.unfocus();
    _inputBarKey.currentState?.closeMenu();
  }

  void _quoteMessage(String id) {
    if (widget.engine.quoteSourceFor(widget.cardId, id) == null) return;
    _inputBarKey.currentState?.closeMenu();
    if (_composerDraft?.quoteId != id) {
      setState(() => _updateComposer(id, _composerPhotos));
    }
    _inputBarKey.currentState?.focusComposer();
  }

  void _cancelQuote() {
    if (_composerDraft?.quoteId == null) return;
    setState(() => _updateComposer(null, _composerPhotos));
    unawaited(_composerDrafts.flush());
  }

  Future<void> _attachComposerPhoto() async {
    final String? scope = _composerScope;
    if (scope == null) return;
    await widget.engine.attachComposerPhoto(scope);
  }

  void _removeComposerPhoto(LunaPickedPhoto photo) {
    setState(
      () => _updateComposer(_composerDraft?.quoteId, [
        for (final current in _composerPhotos)
          if (current != photo) current,
      ]),
    );
    unawaited(_composerDrafts.flush());
  }

  void _clearComposer() {
    if (_composerScope case final scope?) {
      widget.engine.cancelComposerPhotoPick(scope);
    }
    _composerController.clear();
    setState(() => _updateComposer(null, const []));
    widget.engine.updateMergeTyping('', cardId: widget.cardId);
    unawaited(_composerDrafts.flush());
  }

  bool _handleSend(LunaOutgoingMessage message) {
    final String? scope = _composerScope;
    if (!widget.engine.historyHydrated ||
        widget.engine.historyLoadFailed ||
        scope == null) {
      return false;
    }
    final photos = _composerPhotos;
    final quoteId = _composerDraft?.quoteId;
    final ok = widget.engine.sendMessage(
      cardId: widget.cardId,
      scope: scope,
      message: message,
      photos: photos,
      quoteId: quoteId,
    );
    if (!ok) return false;
    widget.engine.cancelComposerPhotoPick(scope);
    _composerController.clear();
    _activateComposerScope();
    return true;
  }

  void _openRoleSettings() {
    unawaited(_composerDrafts.flush());
    _dismissCanvasFocusAndMenu();
    Navigator.of(context).push<void>(
      LunaGlassPageRoute<void>(
        builder: (_) => RoleSettingsScreen(
          cardId: widget.cardId,
          onClearChat: () async {
            await widget.engine.clearRoleChat(widget.cardId);
            if (mounted) {
              _composerController.clear();
              _activateComposerScope();
            }
          },
        ),
      ),
    );
  }

  void _handleBackInvoked(bool didPop, Object? _) {
    if (didPop) {
      _leftChat = true;
      widget.engine.leaveRoleChat(widget.cardId);
      return;
    }
    if (_isPhotoMenuOpen) {
      _inputBarKey.currentState?.closeMenu();
    }
  }

  @override
  Widget build(BuildContext context) {
    final EdgeInsets safePadding = MediaQuery.paddingOf(context);
    final double topButtonTop = safePadding.top + _topVerticalOffset;
    final replySource = _renderedReplySource = _replySource;
    final canSend = _renderedCanSend = _canSend;
    final photos = _renderedPhotos = _composerPhotos;

    return PopScope<Object?>(
      canPop: !_isPhotoMenuOpen,
      onPopInvokedWithResult: _handleBackInvoked,
      child: Scaffold(
        key: LunaChatScreen.screenKey,
        backgroundColor: LunaColors.pureBlack,
        resizeToAvoidBottomInset: false,
        body: LunaPageBackdrop(
          isChat: true,
          adaptiveGlass: true,
          child: Builder(
            builder: (context) {
              final Color glassInk = LunaBackdropStyle.glassForegroundOf(
                context,
              );
              return Stack(
                children: <Widget>[
                  // 1. Continuous conversation feed for this character
                  Positioned.fill(
                    child: RepaintBoundary(
                      child: GestureDetector(
                        behavior: HitTestBehavior.translucent,
                        onTap: _dismissCanvasFocusAndMenu,
                        child: _ConversationDisplayName(
                          cardId: widget.cardId,
                          builder: (context, name) =>
                              ValueListenableBuilder<_ChatFeedView>(
                                valueListenable: _feedView,
                                builder: (context, feed, _) => LunaChatFeed(
                                  conversationId: feed.conversationId,
                                  conversationEntryMessageId:
                                      feed.entryMessageId,
                                  characterDisplayName: name,
                                  messages: feed.messages,
                                  pendingRecallMessageId: feed.recallId,
                                  onReply: _quoteMessage,
                                  onRetry: feed.conversationId == null
                                      ? null
                                      : (id) => widget.engine.retryReply(
                                          widget.cardId,
                                          id,
                                        ),
                                  replyPreviewVisible: replySource != null,
                                  inputBarHeightListenable:
                                      _inputBarVisibleHeight,
                                  suppressNextEntranceAnimation: feed.restored,
                                ),
                              ),
                        ),
                      ),
                    ),
                  ),

                  // 2. Floating Liquid Glass input bar
                  Positioned(
                    left: 0.0,
                    right: 0.0,
                    bottom: 0.0,
                    child: Align(
                      alignment: Alignment.bottomCenter,
                      child: _KeyboardAwareInputBarSlot(
                        child: ConstrainedBox(
                          constraints: const BoxConstraints(maxWidth: 560.0),
                          child: LiquidGlassInputBar(
                            key: _inputBarKey,
                            controller: _composerController,
                            onChanged: _handleComposerTextChanged,
                            onSubmit: canSend ? _handleSend : null,
                            photos: photos,
                            onAttachPhoto: _attachComposerPhoto,
                            onRemovePhoto: _removeComposerPhoto,
                            onClearDraft: _composerScope == null
                                ? null
                                : _clearComposer,
                            replySource: replySource,
                            onCancelReply: _cancelQuote,
                            onMenuOpenChanged: (open) {
                              if (_isPhotoMenuOpen != open) {
                                setState(() => _isPhotoMenuOpen = open);
                              }
                            },
                            onVisibleHeightChanged:
                                _handleInputBarHeightChanged,
                          ),
                        ),
                      ),
                    ),
                  ),

                  // 3. Top-left circular Liquid Glass back button (`←`)
                  Positioned(
                    left: _topHorizontalInset,
                    top: topButtonTop,
                    child: LiquidGlassCircleButton(
                      key: LunaChatScreen.backButtonKey,
                      size: _topButtonSize,
                      rimIntensity: 0.72,
                      bodyAlpha: 0.36,
                      motion: LiquidButtonMotion.dropletSquish,
                      semanticsLabel: '返回',
                      onTap: () {
                        _dismissCanvasFocusAndMenu();
                        Navigator.of(context).pop();
                      },
                      child: LunaGlyph.backArrow(size: 20.0, color: glassInk),
                    ),
                  ),

                  // 4. Top-center Dynamic Liquid Glass status capsule
                  Positioned(
                    left: 0.0,
                    right: 0.0,
                    top: topButtonTop + 1.0,
                    child: Center(
                      child: _ConversationDisplayName(
                        cardId: widget.cardId,
                        builder: (context, name) {
                          return ValueListenableBuilder<AppearanceConfigDto>(
                            valueListenable: LunaRustBridge.appearanceConfig,
                            builder:
                                (
                                  BuildContext context,
                                  AppearanceConfigDto appearance,
                                  _,
                                ) {
                                  final double screenW = MediaQuery.sizeOf(
                                    context,
                                  ).width;
                                  final double maxPillW = (screenW - 144.0)
                                      .clamp(164.0, 264.0);
                                  return ValueListenableBuilder<
                                    LunaTopPillStatus
                                  >(
                                    valueListenable:
                                        widget.engine.topPillStatus,
                                    builder: (context, status, _) =>
                                        LunaTopStatusLiquidPill(
                                          key: LunaChatScreen
                                              .topCenterCapsuleKey,
                                          displayName: name,
                                          isTyping:
                                              status != LunaTopPillStatus.idle,
                                          status: status,
                                          accentColor: Color(
                                            appearance.accentColor,
                                          ),
                                          height: 44.0,
                                          minWidth: 96.0,
                                          maxWidth: maxPillW,
                                        ),
                                  );
                                },
                          );
                        },
                      ),
                    ),
                  ),

                  // 5. Top-right circular Liquid Glass role settings button (`⚙`)
                  Positioned(
                    right: _topHorizontalInset,
                    top: topButtonTop,
                    child: LiquidGlassCircleButton(
                      key: LunaChatScreen.settingsButtonKey,
                      size: _topButtonSize,
                      rimIntensity: 0.72,
                      bodyAlpha: 0.36,
                      motion: LiquidButtonMotion.composeJelly,
                      semanticsLabel: '角色设置',
                      onTap: _openRoleSettings,
                      child: LunaGlyph.settingsGear(
                        size: 20.0,
                        color: glassInk,
                      ),
                    ),
                  ),
                ],
              );
            },
          ),
        ),
      ),
    );
  }
}

class _ConversationDisplayName extends StatefulWidget {
  const _ConversationDisplayName({required this.cardId, required this.builder});

  final String? cardId;
  final Widget Function(BuildContext, String) builder;

  @override
  State<_ConversationDisplayName> createState() =>
      _ConversationDisplayNameState();
}

class _ConversationDisplayNameState extends State<_ConversationDisplayName> {
  late String _name = LunaRustBridge.displayNameFor(widget.cardId);

  @override
  void initState() {
    super.initState();
    LunaRustBridge.personaLibrary.addListener(_handlePersonaChanged);
  }

  @override
  void didUpdateWidget(covariant _ConversationDisplayName oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.cardId != widget.cardId) {
      _name = LunaRustBridge.displayNameFor(widget.cardId);
    }
  }

  void _handlePersonaChanged() {
    final name = LunaRustBridge.displayNameFor(widget.cardId);
    if (name != _name) setState(() => _name = name);
  }

  @override
  void dispose() {
    LunaRustBridge.personaLibrary.removeListener(_handlePersonaChanged);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.builder(context, _name);
}

class _KeyboardAwareInputBarSlot extends StatelessWidget {
  const _KeyboardAwareInputBarSlot({required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) {
    final double safeBottom = MediaQuery.paddingOf(context).bottom;
    final double keyboardInset = MediaQuery.viewInsetsOf(context).bottom;
    final double bottomSpacing = math.max(
      safeBottom + 20.0,
      keyboardInset + 12.0,
    );
    return Padding(
      padding: EdgeInsets.fromLTRB(16.0, 0.0, 16.0, bottomSpacing),
      child: child,
    );
  }
}
