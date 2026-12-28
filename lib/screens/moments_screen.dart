import 'dart:async';
import 'dart:collection';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:luna/screens/luna_chat_list_screen.dart'
    show LunaTopBarCircleButton, formatLunaChatListTime;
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
import 'package:luna/widgets/luna_photo_viewer.dart';

class MomentsScreen extends StatefulWidget {
  const MomentsScreen({super.key, this.profileReady, this.photoLoader});
  final Future<void>? profileReady;
  @visibleForTesting
  final Future<Uint8List> Function(int id)? photoLoader;
  static const Key screenKey = Key('luna_moments_screen');
  @override
  State<MomentsScreen> createState() => _MomentsState();
}

/// Bounded LRU photo cache preserving stable [MemoryImage] identity across
/// [ListView] scroll-off/remount cycles without repeating FRB/SQLite reads.
@visibleForTesting
class MomentPhotoCache {
  MomentPhotoCache({
    this.maxEntries = 24,
    this.maxBytes = 36 * 1024 * 1024,
    Future<Uint8List> Function(int id)? loader,
  }) : _loader = loader ?? ((int id) => momentPhoto(id: id));

  final int maxEntries;
  final int maxBytes;
  final Future<Uint8List> Function(int id) _loader;
  final LinkedHashMap<int, ({MemoryImage image, int bytes})> _entries =
      LinkedHashMap<int, ({MemoryImage image, int bytes})>();
  final Map<int, Future<MemoryImage>> _inFlight = <int, Future<MemoryImage>>{};
  int _totalBytes = 0;

  @visibleForTesting
  int get length => _entries.length;

  MemoryImage? peek(int id) {
    final entry = _entries.remove(id);
    if (entry == null) return null;
    _entries[id] = entry;
    return entry.image;
  }

  Future<MemoryImage> load(int id) {
    if (peek(id) case final cached?) return Future<MemoryImage>.value(cached);
    return _inFlight.putIfAbsent(id, () async {
      try {
        final bytes = await _loader(id);
        final image = MemoryImage(bytes);
        _put(id, image, bytes.lengthInBytes);
        return image;
      } finally {
        _inFlight.remove(id);
      }
    });
  }

  void _put(int id, MemoryImage image, int bytes) {
    final previous = _entries.remove(id);
    if (previous != null) _totalBytes -= previous.bytes;
    if (bytes > maxBytes) return;
    _entries[id] = (image: image, bytes: bytes);
    _totalBytes += bytes;
    while (_entries.length > maxEntries || _totalBytes > maxBytes) {
      final oldestKey = _entries.keys.first;
      final removed = _entries.remove(oldestKey);
      if (removed != null) _totalBytes -= removed.bytes;
    }
  }

  void evict(int id) {
    final removed = _entries.remove(id);
    if (removed != null) _totalBytes -= removed.bytes;
  }

  void clear() {
    _entries.clear();
    _totalBytes = 0;
  }
}

enum _Action { write, photo, invite, mute, delete }

class _MomentsState extends State<MomentsScreen> {
  final _scroll = ScrollController();
  final _posts = <MomentDto>[];
  final _pending = <int?, bool>{}; // null = new post, true = optimistic like
  late final MomentPhotoCache _photoCache = MomentPhotoCache(
    loader: widget.photoLoader,
  );
  bool _editing = false;
  bool _refreshPending = false;
  bool _visibilityChanged = false;
  bool _more = false, _busy = false, _failed = false, _loaded = false;

  @override
  void initState() {
    super.initState();
    LunaRustBridge.personaLibrary.addListener(_refresh);
    LunaUserProfile.nickname.addListener(_profileChanged);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _refresh();
    });
  }

  @override
  void dispose() {
    LunaRustBridge.personaLibrary.removeListener(_refresh);
    LunaUserProfile.nickname.removeListener(_profileChanged);
    _photoCache.clear();
    _scroll.dispose();
    super.dispose();
  }

  void _refresh() {
    if (!Platform.isAndroid && !LunaRustBridge.hasMemoryStorage) return;
    if (_busy || _pending.isNotEmpty) {
      _refreshPending = true;
      return;
    }
    _refreshPending = false;
    unawaited(_load());
  }

  Future<void> _load({bool append = false}) async {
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
      final rows = <MomentDto>[];
      int? cursor = append ? _posts.lastOrNull?.id : null;
      bool more;
      do {
        final page = await momentsBefore(before: cursor);
        // An editor may have submitted a newer row while this read was in flight.
        if (!mounted || _refreshPending) return;
        rows.addAll(page);
        more = page.length == 30;
        cursor = page.lastOrNull?.id;
      } while (!append && more && rows.length < _posts.length);
      if (!append && _posts.isEmpty && widget.profileReady != null) {
        // Read in parallel, but never publish a timeline with a placeholder name.
        if (_failed) {
          await LunaUserProfile.load();
        } else {
          await widget.profileReady;
        }
        if (!mounted || _refreshPending) return;
      }
      if (!append) _posts.clear();
      _posts.addAll(rows);
      if (_visibilityChanged) _photoCache.clear();
      _more = more;
      _failed = false;
      _visibilityChanged = false;
    } catch (_) {
      if (!mounted || _refreshPending) return;
      _failed = true;
      // Never leave newly hidden posts or comments visible after a failed reload.
      if (_visibilityChanged) {
        _posts.clear();
        _photoCache.clear();
      }
      if (_posts.isNotEmpty) showLunaToast(context, '动态加载失败', isError: true);
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          if (!_refreshPending) _loaded = true;
        });
        if (_refreshPending) _refresh();
      }
    }
  }

  Future<bool> _mutate(
    int? id,
    Future<MomentDto?> Function() write, {
    bool like = false,
  }) => _write(id, like, () async {
    final updated = await write();
    if (!mounted) return;
    if (id == null) {
      _posts.insert(0, updated!);
      if (_scroll.hasClients) _scroll.jumpTo(0);
    } else {
      final index = _posts.indexWhere((p) => p.id == id);
      if (index >= 0) {
        if (updated == null) {
          _posts.removeAt(index);
          _photoCache.evict(id);
          if (_posts.isEmpty && _more) _refreshPending = true;
        } else {
          _posts[index] = updated;
        }
      }
    }
  });

  Future<bool> _write(
    int? id,
    bool like,
    Future<void> Function() commit,
  ) async {
    if (_pending.containsKey(id)) return false;
    if (_busy) _refreshPending = true;
    setState(() => _pending[id] = like);
    try {
      await commit();
      return true;
    } catch (_) {
      if (mounted) showLunaToast(context, '操作未完成，请稍后重试', isError: true);
      return false;
    } finally {
      if (mounted) {
        setState(() => _pending.remove(id));
        if (_refreshPending) _refresh();
      }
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

  Future<Uint8List?> _pick() async {
    try {
      final picked = await LunaPhotoPicker.pickPhoto();
      if (picked == null || !mounted) return null;
      final file = File(picked.path);
      if (await file.length() > 12 * 1024 * 1024) {
        if (mounted) showLunaToast(context, '图片不能超过 12 MB', isError: true);
        return null;
      }
      return await file.readAsBytes();
    } catch (_) {
      if (mounted) showLunaToast(context, '无法读取图片', isError: true);
      return null;
    }
  }

  Future<void> _compose({
    bool photo = false,
    MomentDto? post,
    MomentCommentDto? reply,
  }) async {
    if (_editing || _pending.containsKey(post?.id)) return;
    _editing = true;
    try {
      await _edit(post?.id, reply, photo);
    } finally {
      _editing = false;
    }
  }

  Future<void> _edit(int? id, MomentCommentDto? reply, bool photo) async {
    final MomentDraftDto? draft;
    try {
      draft = await momentDraft(post: id, replyTo: reply?.id, withPhoto: photo);
    } catch (_) {
      if (mounted) showLunaToast(context, '草稿读取失败', isError: true);
      return;
    }
    if (!mounted) return;
    var attachment = draft?.photo;
    if (photo && attachment == null) {
      attachment = await _pick();
      if (!mounted || attachment == null) return;
    }
    var body = draft?.body ?? '';
    var saved = draft ?? const MomentDraftDto(body: '');
    Timer? debounce;
    var pending = Future<void>.value();
    // Serialize updates, including photo replacements. Publishing waits for
    // the last write so a delayed save cannot resurrect a published draft.
    void flush() {
      debounce?.cancel();
      final next = MomentDraftDto(body: body, photo: attachment);
      pending = pending.then((_) async {
        if (saved == next) return;
        try {
          await saveMomentDraft(
            post: id,
            replyTo: reply?.id,
            withPhoto: photo,
            body: next.body,
            photo: identical(saved.photo, next.photo) ? null : next.photo,
          );
          saved = next;
        } catch (_) {
          if (mounted) showLunaToast(context, '草稿保存失败', isError: true);
        }
      });
    }

    if (photo) flush();
    final lifecycle = AppLifecycleListener(onInactive: flush);
    final String? text;
    try {
      text = await showLunaGlassTextEditor(
        context,
        title: id != null
            ? (reply == null ? '评论' : '回复 ${_name(reply.author)}')
            : photo
            ? '配上文字'
            : '分享这一刻',
        initialText: body,
        onChanged: (value) {
          body = value;
          debounce?.cancel();
          debounce = Timer(const Duration(milliseconds: 300), flush);
        },
        limit: 1200,
        maxLines: 6,
        allowEmpty: photo,
        preview: !photo
            ? null
            : StatefulBuilder(
                builder: (context, update) => GestureDetector(
                  onTap: () async {
                    final next = await _pick();
                    if (next != null && mounted && context.mounted) {
                      update(() => attachment = next);
                      flush();
                    }
                  },
                  child: ClipRRect(
                    borderRadius: BorderRadius.circular(prism.AppCorner.md),
                    child: Image(
                      image: _thumbnail(context, MemoryImage(attachment!), 96),
                      height: 96,
                      fit: BoxFit.contain,
                    ),
                  ),
                ),
              ),
        confirmLabel: id == null ? '发布' : '发送',
      );
    } finally {
      lifecycle.dispose();
      flush();
      await pending;
    }
    final submitted = text;
    if (!mounted || submitted == null) return;
    await _mutate(
      id,
      () => id == null
          ? publishMoment(body: submitted, photo: attachment)
          : commentMoment(id: id, replyTo: reply?.id, body: submitted),
    );
  }

  String _commentLine(MomentCommentDto comment) {
    final target = comment.replyAuthor;
    final prefix = target == null ? '' : '回复 ${_name(target)}：';
    return '${_name(comment.author)}：$prefix${comment.body}';
  }

  Future<void> _comment(MomentDto post, MomentCommentDto comment) async {
    if (comment.author.isNotEmpty) {
      await _compose(post: post, reply: comment);
    } else if (await showLunaDestructiveConfirmation(
          context,
          title: '删除这条评论？',
          confirmLabel: '删除',
        ) &&
        mounted) {
      await _mutate(
        post.id,
        () => deleteMomentComment(post: post.id, id: comment.id),
      );
    }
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
    if (manage) {
      await _write(null, false, () async {
        await muteMomentAuthor(cardId: id, muted: !muted.contains(id));
        _visibilityChanged = true;
        _refreshPending = true;
      });
    } else {
      await _mutate(
        post?.id,
        () => inviteMomentAuthor(
          cardId: id,
          post: post?.id,
          localOffsetMinutes: DateTime.now().timeZoneOffset.inMinutes,
        ),
      );
    }
  }

  Future<void> _actions([MomentDto? post]) async {
    final action = await showLunaChoices<_Action>(context, [
      if (post == null) ...[
        (_Action.write, '发文字', (c) => LunaGlyph.rename(color: c)),
        (_Action.photo, '发图片', (c) => LunaGlyph.photo(color: c)),
        if (_pending.isEmpty)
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
          await _mutate(
            post!.id,
            () => changeMoment(id: post.id, delete: true),
          );
        }
    }
  }

  Widget _card(BuildContext context, MomentDto post) {
    final busy = _busy || _pending.containsKey(post.id);
    final liked = (_pending[post.id] ?? false) != post.liked;
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final label = formatLunaChatListTime(post.createdMs);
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
                  onPressed: busy ? null : () => _actions(post),
                  icon: LunaGlyph.more(color: ink),
                ),
              ],
            ),
            if (post.body.isNotEmpty)
              Padding(
                padding: const EdgeInsets.fromLTRB(0, 6, 6, 6),
                child: _PostText(post.body),
              ),
            if (post.hasPhoto)
              _Photo(
                key: ValueKey(post.id),
                id: post.id,
                cache: _photoCache,
              ),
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
                  tooltip: liked ? '取消喜欢' : '喜欢',
                  onPressed: busy
                      ? null
                      : () => _mutate(
                          post.id,
                          () => changeMoment(id: post.id, delete: false),
                          like: true,
                        ),
                  icon: LunaGlyph.heart(
                    color: liked
                        ? prism.Theme.of(context).colorScheme.primary
                        : ink,
                    filled: liked,
                  ),
                ),
                IconButton(
                  tooltip: '评论',
                  onPressed: busy ? null : () => _compose(post: post),
                  icon: LunaGlyph.reply(color: ink),
                ),
              ],
            ),
            for (final comment in post.comments)
              Padding(
                padding: const EdgeInsets.only(bottom: 6, right: 6),
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onTap: busy ? null : () => _comment(post, comment),
                  child: Text(_commentLine(comment)),
                ),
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
                  padding: const EdgeInsets.fromLTRB(20, 10, 16, 8),
                  child: SizedBox(
                    height: 46,
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.center,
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
                        if (_busy || _pending.containsKey(null))
                          const Padding(
                            padding: EdgeInsets.all(12),
                            child: SizedBox.square(
                              dimension: 20,
                              child: CircularProgressIndicator(strokeWidth: 2),
                            ),
                          )
                        else
                          LunaTopBarCircleButton(
                            buttonKey: const Key('luna_moments_add'),
                            semanticsLabel: '发布动态',
                            onPressed: _actions,
                            child: LunaGlyph.plus(size: 21, color: ink),
                          ),
                      ],
                    ),
                  ),
                ),
                Expanded(
                  child:
                      _posts.isEmpty &&
                          (!_loaded || _busy || _pending.containsKey(null))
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
                                    onPressed: _busy || _pending.isNotEmpty
                                        ? null
                                        : () => _load(append: true),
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

ResizeImage _thumbnail(BuildContext context, MemoryImage image, double height) {
  final scale = MediaQuery.devicePixelRatioOf(context);
  return ResizeImage(
    image,
    width: (MediaQuery.sizeOf(context).width * scale).ceil(),
    height: (height * scale).ceil(),
    policy: ResizeImagePolicy.fit,
  );
}

class _Photo extends StatefulWidget {
  const _Photo({super.key, required this.id, required this.cache});
  final int id;
  final MomentPhotoCache cache;
  @override
  State<_Photo> createState() => _PhotoState();
}

class _PhotoState extends State<_Photo> {
  MemoryImage? _cached;
  Future<MemoryImage>? _pending;

  @override
  void initState() {
    super.initState();
    _initPhoto();
  }

  @override
  void didUpdateWidget(covariant _Photo oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.id != widget.id || oldWidget.cache != widget.cache) {
      _initPhoto();
    }
  }

  void _initPhoto() {
    _cached = widget.cache.peek(widget.id);
    _pending = _cached == null ? widget.cache.load(widget.id) : null;
  }

  Widget _renderPhoto(BuildContext context, MemoryImage image) {
    final tag = 'moment:${widget.id}';
    return GestureDetector(
      onTap: () => showLunaMemoryPhoto(context, image, tag),
      child: Hero(
        tag: tag,
        child: ClipRRect(
          borderRadius: BorderRadius.circular(prism.AppCorner.lg),
          child: Image(
            image: _thumbnail(context, image, 236),
            fit: BoxFit.contain,
            height: 236,
            errorBuilder: (_, _, _) => const Text('图片加载失败'),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    if (_cached case final image?) return _renderPhoto(context, image);
    return FutureBuilder<MemoryImage>(
      future: _pending,
      builder: (context, snapshot) {
        if (snapshot.hasError) return const Text('图片加载失败');
        if (snapshot.data case final image?) {
          _cached = image;
          return _renderPhoto(context, image);
        }
        return const SizedBox(height: 236);
      },
    );
  }
}

class _PostText extends StatefulWidget {
  const _PostText(this.text);
  final String text;
  @override
  State<_PostText> createState() => _PostTextState();
}

class _PostTextState extends State<_PostText> {
  bool expanded = false;
  @override
  Widget build(BuildContext context) {
    if (widget.text.length < 160 && '\n'.allMatches(widget.text).length < 6) {
      return Text(widget.text);
    }
    return GestureDetector(
      onTap: () => setState(() => expanded = !expanded),
      child: Text(
        widget.text,
        maxLines: expanded ? null : 6,
        overflow: expanded ? TextOverflow.visible : TextOverflow.ellipsis,
      ),
    );
  }
}
