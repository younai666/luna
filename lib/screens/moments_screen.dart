import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:luna/services/luna_photo_picker.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/services/luna_user_profile.dart';
import 'package:luna/src/rust/api/moments.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_character_avatar.dart';
import 'package:luna/widgets/luna_choices.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_floating_navigation_dock.dart';
import 'package:luna/widgets/luna_glass_text_editor.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';

class MomentsScreen extends StatefulWidget {
  const MomentsScreen({super.key});
  static const Key screenKey = Key('luna_moments_screen');
  @override
  State<MomentsScreen> createState() => _MomentsState();
}

enum _Action { write, photo, invite, mute, delete }

class _MomentsState extends State<MomentsScreen> {
  final _scroll = ScrollController();
  final _posts = <MomentDto>[];
  bool _more = false, _busy = false, _failed = false;

  @override
  void initState() {
    super.initState();
    LunaRustBridge.personaLibrary.addListener(_refresh);
    LunaUserProfile.nickname.addListener(_profileChanged);
    _refresh();
  }

  @override
  void dispose() {
    LunaRustBridge.personaLibrary.removeListener(_refresh);
    LunaUserProfile.nickname.removeListener(_profileChanged);
    _scroll.dispose();
    super.dispose();
  }

  void _refresh() {
    if (Platform.isAndroid || LunaRustBridge.hasMemoryStorage) {
      unawaited(_run());
    }
  }

  Future<void> _run({
    Future<void> Function()? write,
    int? changed,
    bool append = false,
    bool top = false,
  }) async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      if (Platform.isAndroid && !LunaRustBridge.hasMemoryStorage) {
        await LunaRustBridge.ensureInitialized();
        if (!mounted) return;
        if (!LunaRustBridge.hasMemoryStorage) {
          throw StateError('Moments storage unavailable');
        }
      }
      await write?.call();
      if (!mounted) return;
      if (changed != null) {
        final page = await momentsBefore(before: changed + 1);
        if (!mounted) return;
        final index = _posts.indexWhere((p) => p.id == changed);
        if (index >= 0) {
          if (page.firstOrNull?.id == changed) {
            _posts[index] = page.first;
          } else {
            _posts.removeAt(index);
          }
        }
        return;
      }
      final rows = append ? [..._posts] : <MomentDto>[];
      final target = append
          ? rows.length + 1
          : top
          ? 1
          : _posts.length;
      bool more;
      do {
        final page = await momentsBefore(before: rows.lastOrNull?.id);
        rows.addAll(page);
        more = page.length == 30;
      } while (more && rows.length < target && mounted);
      if (!mounted) return;
      _posts
        ..clear()
        ..addAll(rows);
      _more = more;
      _failed = false;
      if (top && _scroll.hasClients) _scroll.jumpTo(0);
    } catch (_) {
      if (!mounted) return;
      if (write == null) _failed = true;
      showLunaToast(
        context,
        write == null ? '动态加载失败' : '操作未完成，请稍后重试',
        isError: true,
      );
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  void _profileChanged() => setState(() {});

  String _name(String id) {
    if (id.isNotEmpty) return LunaRustBridge.displayNameFor(id);
    final name = LunaUserProfile.nickname.value.trim();
    return name.isEmpty ? '我' : name;
  }

  Widget _avatar(String id, double size) => LunaCharacterAvatar(
    cardId: id,
    displayName: _name(id),
    size: size,
    avatarPath: LunaRustBridge.characterCard(id)?.avatarPath ?? '',
  );

  Future<void> _compose({bool photo = false, MomentDto? post}) async {
    Uint8List? bytes;
    if (photo) {
      try {
        final picked = await LunaPhotoPicker.pickPhoto();
        if (picked == null || !mounted) return;
        final file = File(picked.path);
        if (await file.length() > 12 * 1024 * 1024) {
          if (mounted) showLunaToast(context, '图片不能超过 12 MB', isError: true);
          return;
        }
        bytes = await file.readAsBytes();
      } catch (_) {
        if (mounted) showLunaToast(context, '无法读取图片', isError: true);
        return;
      }
    }
    if (!mounted) return;
    final text = await showLunaGlassTextEditor(
      context,
      title: post != null
          ? '评论'
          : photo
          ? '配上文字'
          : '分享这一刻',
      initialText: '',
      limit: 1200,
      maxLines: 6,
      allowEmpty: photo,
      preview: bytes == null
          ? null
          : ClipRRect(
              borderRadius: BorderRadius.circular(prism.AppCorner.md),
              child: Image.memory(
                bytes,
                height: 96,
                cacheHeight: 288,
                fit: BoxFit.contain,
              ),
            ),
      confirmLabel: post == null ? '发布' : '发送',
    );
    if (!mounted || text == null) return;
    await _run(
      top: post == null,
      changed: post?.id,
      write: () => post == null
          ? publishMoment(body: text, photo: bytes)
          : commentMoment(id: post.id, body: text),
    );
  }

  Future<void> _roles({MomentDto? post, bool manage = false}) async {
    final List<String> muted;
    try {
      muted = await mutedMomentAuthors();
    } catch (_) {
      if (mounted) showLunaToast(context, '无法读取角色', isError: true);
      return;
    }
    if (!mounted) return;
    final choices = <LunaChoice<String>>[
      for (final card in LunaRustBridge.personaLibrary.value.cards)
        if (manage || !muted.contains(card.id))
          (
            card.id,
            manage
                ? '${muted.contains(card.id) ? '显示' : '隐藏'} ${_name(card.id)}'
                : _name(card.id),
            (_) => _avatar(card.id, 26),
          ),
    ];
    if (choices.isEmpty) return showLunaToast(context, '暂无可邀请的角色');
    final id = await showLunaChoices<String>(
      context,
      choices,
      title: manage
          ? '动态可见性'
          : post == null
          ? '邀请角色发动态'
          : '分享这条正文并邀请评论',
    );
    if (!mounted || id == null) return;
    await _run(
      top: post == null,
      changed: post?.id,
      write: () => manage
          ? muteMomentAuthor(cardId: id, muted: !muted.contains(id))
          : inviteMomentAuthor(
              cardId: id,
              post: post?.id,
              localOffsetMinutes: DateTime.now().timeZoneOffset.inMinutes,
            ),
    );
  }

  Future<void> _actions([MomentDto? post]) async {
    final action = await showLunaChoices<_Action>(context, [
      if (post == null) ...[
        (_Action.write, '发文字', (c) => LunaGlyph.rename(color: c)),
        (_Action.photo, '发图片', (c) => LunaGlyph.photo(color: c)),
        (
          _Action.mute,
          '管理可见角色',
          (c) => LunaGlyph.eye(color: c, obscured: false),
        ),
      ],
      if (post == null || post.body.isNotEmpty)
        (
          _Action.invite,
          post == null ? '邀请角色发动态' : '邀请角色评论',
          (c) => LunaGlyph.everyone(color: c),
        ),
      if (post != null)
        (_Action.delete, '删除动态', (c) => LunaGlyph.trash(color: c)),
    ]);
    if (action == null || !mounted) return;
    switch (action) {
      case _Action.write:
        await _compose();
      case _Action.photo:
        await _compose(photo: true);
      case _Action.invite:
        await _roles(post: post);
      case _Action.mute:
        await _roles(manage: true);
      case _Action.delete:
        if (await showLunaDestructiveConfirmation(
              context,
              title: '删除这条动态和评论？',
              confirmLabel: '删除',
            ) &&
            mounted) {
          await _run(
            changed: post!.id,
            write: () => changeMoment(id: post.id, delete: true),
          );
        }
    }
  }

  Widget _card(BuildContext context, MomentDto post) {
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final date = DateTime.fromMillisecondsSinceEpoch(post.createdMs);
    final time = TimeOfDay.fromDateTime(date).format(context);
    final label = DateUtils.isSameDay(date, DateTime.now())
        ? time
        : '${date.month}月${date.day}日 $time';
    return LunaSurface(
      key: ValueKey(post.id),
      borderRadius: prism.AppCorner.xl,
      padding: const EdgeInsets.fromLTRB(16, 10, 10, 10),
      child: DefaultTextStyle.merge(
        style: TextStyle(color: ink, fontSize: 15, height: 1.45),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                if (post.author.isEmpty)
                  DecoratedBox(
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      color: ink.withValues(alpha: .08),
                    ),
                    child: SizedBox.square(
                      dimension: 36,
                      child: Center(child: LunaGlyph.persona(color: ink)),
                    ),
                  )
                else
                  _avatar(post.author, 36),
                const SizedBox(width: 10),
                Expanded(
                  child: Text(
                    _name(post.author),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontWeight: FontWeight.w600),
                  ),
                ),
                IconButton(
                  tooltip: '更多操作',
                  onPressed: _busy ? null : () => _actions(post),
                  icon: LunaGlyph.more(color: ink),
                ),
              ],
            ),
            if (post.body.isNotEmpty)
              Padding(
                padding: const EdgeInsets.fromLTRB(0, 6, 6, 6),
                child: Text(post.body),
              ),
            if (post.hasPhoto) _Photo(key: ValueKey(post.id), id: post.id),
            Row(
              children: [
                Expanded(
                  child: Text(
                    label,
                    style: TextStyle(
                      color: ink.withValues(alpha: .72),
                      fontSize: 14,
                    ),
                  ),
                ),
                IconButton(
                  tooltip: post.liked ? '取消喜欢' : '喜欢',
                  onPressed: _busy
                      ? null
                      : () => _run(
                          changed: post.id,
                          write: () => changeMoment(id: post.id, delete: false),
                        ),
                  icon: LunaGlyph.sparkleStar(
                    color: post.liked
                        ? prism.Theme.of(context).colorScheme.primary
                        : ink,
                    filled: post.liked,
                  ),
                ),
                IconButton(
                  tooltip: '评论',
                  onPressed: _busy ? null : () => _compose(post: post),
                  icon: LunaGlyph.reply(color: ink),
                ),
              ],
            ),
            for (final comment in post.comments)
              Padding(
                padding: const EdgeInsets.only(bottom: 6, right: 6),
                child: Text('${_name(comment.author)}：${comment.body}'),
              ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    key: MomentsScreen.screenKey,
    backgroundColor: Colors.transparent,
    body: LunaPageBackdrop(
      isChat: false,
      adaptiveGlass: true,
      child: Builder(
        builder: (context) {
          final ink = LunaBackdropStyle.pageForegroundOf(context);
          final bottom = LunaFloatingNavigationDock.insetOf(context);
          return SafeArea(
            bottom: false,
            child: Column(
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(20, 10, 12, 8),
                  child: Row(
                    children: [
                      Expanded(
                        child: Semantics(
                          header: true,
                          child: Text(
                            '朋友圈',
                            style: TextStyle(
                              color: ink,
                              fontSize: 22,
                              fontWeight: FontWeight.w700,
                            ),
                          ),
                        ),
                      ),
                      if (_busy)
                        const Padding(
                          padding: EdgeInsets.all(14),
                          child: SizedBox.square(
                            dimension: 20,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          ),
                        )
                      else
                        IconButton(
                          key: const Key('luna_moments_add'),
                          tooltip: '发布动态',
                          onPressed: _actions,
                          icon: LunaGlyph.plus(color: ink),
                        ),
                    ],
                  ),
                ),
                Expanded(
                  child: _posts.isEmpty && _busy
                      ? const SizedBox.shrink()
                      : _posts.isEmpty
                      ? Center(
                          child: Padding(
                            padding: EdgeInsets.only(bottom: bottom),
                            child: LunaSurface(
                              borderRadius: prism.AppCorner.xl,
                              onTap: _failed ? _refresh : _actions,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 24,
                                vertical: 16,
                              ),
                              child: Text(
                                _failed ? '重新加载' : '分享第一条动态',
                                style: TextStyle(
                                  color: LunaBackdropStyle.glassForegroundOf(
                                    context,
                                  ),
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                            ),
                          ),
                        )
                      : ListView.separated(
                          controller: _scroll,
                          padding: EdgeInsets.fromLTRB(16, 6, 16, bottom + 16),
                          itemCount: _posts.length + (_more ? 1 : 0),
                          separatorBuilder: (_, _) =>
                              const SizedBox(height: 12),
                          itemBuilder: (context, i) => i < _posts.length
                              ? _card(context, _posts[i])
                              : Center(
                                  child: IconButton(
                                    tooltip: '加载更多',
                                    onPressed: _busy
                                        ? null
                                        : () => _run(append: true),
                                    icon: LunaGlyph.downArrow(color: ink),
                                  ),
                                ),
                        ),
                ),
              ],
            ),
          );
        },
      ),
    ),
  );
}

class _Photo extends StatefulWidget {
  const _Photo({super.key, required this.id});
  final int id;
  @override
  State<_Photo> createState() => _PhotoState();
}

class _PhotoState extends State<_Photo> {
  late final _photo = momentPhoto(id: widget.id);
  @override
  Widget build(BuildContext context) => FutureBuilder<Uint8List>(
    future: _photo,
    builder: (context, snapshot) {
      if (snapshot.hasError) return const Text('图片加载失败');
      if (snapshot.data case final bytes?) {
        return ClipRRect(
          borderRadius: BorderRadius.circular(prism.AppCorner.lg),
          child: Image.memory(
            bytes,
            cacheWidth: 1080,
            fit: BoxFit.contain,
            height: 236,
            errorBuilder: (_, _, _) => const Text('图片加载失败'),
          ),
        );
      }
      return const SizedBox(height: 236);
    },
  );
}
