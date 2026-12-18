part of 'character_memory_screen.dart';

enum _Action { add, load, save, undo }

const _files = MethodChannel('com.luna.luna/media');
String get _localDay =>
    LunaRustBridge.formatDeviceLocalTime(DateTime.now()).substring(0, 10);

Widget _button(
  BuildContext context,
  String label,
  VoidCallback? tap, {
  bool primary = false,
}) {
  final ink = LunaBackdropStyle.glassForegroundOf(context);
  final color = prism.Theme.of(context).colorScheme.primary;
  return prism.PressSurface(
    fill: primary && tap != null ? color : ink.withValues(alpha: .06),
    shape: prism.AppShape.full,
    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
    onPressed: tap,
    child: Text(
      label,
      style: TextStyle(
        fontSize: 14,
        fontWeight: FontWeight.w600,
        color: tap == null
            ? _muted(context)
            : primary
            ? LunaColors.onFill(color)
            : ink,
      ),
    ),
  );
}

Future<T?> _choose<T>(
  BuildContext context,
  String title,
  Map<T, String> options,
) => showLunaGlassPopup<T>(
  context,
  builder: (ctx) => _memoryDialog(
    ctx,
    SingleChildScrollView(
      padding: const EdgeInsets.all(20),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(title, style: _sectionStyle(ctx)),
          for (final e in options.entries)
            Padding(
              padding: const EdgeInsets.only(top: 12),
              child: _button(ctx, e.value, () => Navigator.pop(ctx, e.key)),
            ),
        ],
      ),
    ),
  ),
);

extension _TransferFlow on _CharacterMemoryScreenState {
  Future<void> _transfer(_Action action, CharacterMemoryVaultDto vault) async {
    final id = vault.cardId;
    try {
      if (action == _Action.save) {
        final plain = await _choose(context, '导出私聊记忆', {
          false: 'JSON',
          true: 'TXT',
        });
        if (plain == null || !mounted) return;
        final text = await exportMemories(
          cardId: id,
          plain: plain,
          today: _localDay,
        );
        if (!mounted) return;
        final ok = await _files.invokeMethod<bool>('saveCharacterCardFile', {
          'name': 'Luna-$_localDay.${plain ? 'txt' : 'json'}',
          'mimeType': plain ? 'text/plain' : 'application/json',
          'bytes': utf8.encode(text),
        });
        if (mounted && ok == true) showLunaToast(context, '已导出记忆');
        return;
      }
      late Future<int> Function() write;
      if (action == _Action.undo) {
        final batches = await memoryBatches(cardId: id);
        if (!mounted) return;
        if (batches.isEmpty) {
          showLunaToast(context, '暂无可撤销的导入');
          return;
        }
        final batch = await _choose(context, '撤销导入', {
          for (final b in batches)
            b: '${DateTime.fromMillisecondsSinceEpoch(b.imported.toInt()).toString().substring(0, 16)} · ${b.count} 条',
        });
        if (batch == null || !mounted) return;
        if (!await showLunaDestructiveConfirmation(
          context,
          title: '撤销这次导入？',
          message: '已修改或被后续聊天确认的记忆会保留。',
          confirmLabel: '撤销',
        )) {
          return;
        }
        write = () => undoMemoryBatch(cardId: id, batch: batch.id);
      } else {
        final entries = await showLunaGlassPopup<List<PortableMemory>>(
          context,
          builder: (_) => _ImportPanel(vault),
        );
        if (entries == null || entries.isEmpty || !mounted) return;
        write = () =>
            importMemories(cardId: id, entries: entries, today: _localDay);
      }
      if (!mounted) return;
      await _changeVault(id, () async {
        final count = await write();
        final next = await LunaRustBridge.loadMemoryVault(cardId: id);
        if (mounted) {
          showLunaToast(
            context,
            '已${action == _Action.undo ? '撤销' : '导入'} $count 条记忆',
          );
        }
        return next;
      }, failure: '记忆操作失败');
    } catch (e) {
      if (mounted) {
        showLunaToast(context, e is String ? e : '无法完成记忆操作', isError: true);
      }
    }
  }
}

class _ImportPanel extends StatefulWidget {
  const _ImportPanel(this.vault);
  final CharacterMemoryVaultDto vault;
  @override
  State<_ImportPanel> createState() => _ImportPanelState();
}

class _ImportPanelState extends State<_ImportPanel> {
  final _text = TextEditingController();
  final _selected = <int>{};
  List<PortableMemory>? _notes;
  int _skipped = 0;
  bool _busy = false;
  String? _error;
  String? _file;
  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  Future<void> _run(Future<void> Function() task) async {
    FocusScope.of(context).unfocus();
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await task();
    } catch (e) {
      _error = e is String
          ? e
          : e is FormatException
          ? '请选择 UTF-8 文本文件'
          : '无法读取记忆，请检查文件或模型配置';
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _pick() async {
    final path = await _files.invokeMethod<String>('pickCharacterCardFile');
    if (path == null) return;
    final file = File(path);
    try {
      if (await file.length() > 16 * 1024 * 1024) throw '文件超过 16 MB';
      _file = await file.readAsString();
    } finally {
      await file.delete();
    }
    if (mounted) await _preview(false);
  }

  Future<void> _preview(bool smart) async {
    final source = _file ?? _text.text;
    if (source.trim().isEmpty) {
      throw '请先粘贴记忆或选择文件';
    }
    if (smart) {
      final ok = await _choose(context, '将资料发送至当前文本模型整理，可能产生费用。', {
        true: '继续整理',
        false: '取消',
      });
      if (ok != true || !mounted) return;
    }
    final result = await previewMemories(
      cardId: widget.vault.cardId,
      source: source,
      smart: smart,
    );
    if (result.entries.isEmpty) {
      throw '已跳过 ${result.skipped} 条重复记忆';
    }
    _skipped = result.skipped;
    _notes = result.entries.toList();
    _selected.clear();
    for (final (i, n) in _notes!.indexed) {
      if (n.conflict != null ||
          (n.expiresOn != null && n.expiresOn!.compareTo(_localDay) < 0)) {
        continue;
      }
      _selected.add(i);
    }
  }

  PortableMemory _copy(PortableMemory n, String text) => PortableMemory(
    content: text,
    date: text == n.content ? n.date : null,
    expiresOn: n.expiresOn,
    importance: n.importance,
    archived: n.archived,
    topic: n.topic,
    phase: n.phase,
    conflict: null,
  );
  Future<void> _edit(int i) async {
    final note = _notes![i];
    final result = await showLunaGlassPopup<_MemoryEdit>(
      context,
      builder: (_) => _MemoryEditor(
        title: '编辑记忆',
        content: note.content,
        impressionLimit: 180,
      ),
    );
    if (!mounted || result == null || result.content.trim().isEmpty) return;
    setState(() {
      _notes![i] = _copy(note, result.content.trim());
      _selected.add(i);
    });
  }

  Widget _row(int i) {
    final n = _notes![i];
    final selected = _selected.contains(i);
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    return Row(
      children: [
        Semantics(
          checked: selected,
          label: '选择第 ${i + 1} 条',
          child: prism.PressSurface(
            fill: Colors.transparent,
            shape: prism.AppShape.full,
            padding: const EdgeInsets.all(11),
            onPressed: () => setState(() {
              if (selected) {
                _selected.remove(i);
              } else {
                _selected.add(i);
              }
            }),
            child: Container(
              height: 21,
              width: 21,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                border: Border.all(color: selected ? ink : _muted(context)),
              ),
              child: selected ? LunaGlyph.check(size: 15, color: ink) : null,
            ),
          ),
        ),
        Expanded(
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: () => _edit(i),
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: 11),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    '${n.expiresOn != null && n.expiresOn!.compareTo(_localDay) < 0
                        ? '已过期 · '
                        : n.archived
                        ? '已归档 · '
                        : ''}${n.content}',
                    style: _memoryStyle(context),
                  ),
                  if (n.conflict case final old?)
                    Text(
                      old.startsWith('角色设定') ? old : '同主题：$old',
                      style: _memoryStyle(context)
                          .copyWith(color: _muted(context)),
                    ),
                ],
              ),
            ),
          ),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final notes = _notes;
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    return _memoryDialog(
      context,
      SingleChildScrollView(
        padding: const EdgeInsets.all(18),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              notes == null
                  ? '导入记忆'
                  : '已选 ${_selected.length} / ${notes.length} 条',
              style: _sectionStyle(context),
            ),
            const SizedBox(height: 14),
            if (notes == null) ...[
              if (_file == null)
                TextField(
                  controller: _text,
                  readOnly: _busy,
                  contextMenuBuilder: buildLunaTextMenu,
                  minLines: 4,
                  maxLines: 7,
                  style: _memoryStyle(context),
                  decoration: InputDecoration(
                    hintText: '粘贴记忆内容…',
                    hintStyle: _memoryStyle(context)
                        .copyWith(color: _muted(context)),
                    filled: true,
                    fillColor: ink.withValues(alpha: .07),
                    border: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(prism.AppCorner.lg),
                      borderSide: BorderSide.none,
                    ),
                  ),
                )
              else
                Text('已选择文件', style: _memoryStyle(context)),
            ] else ...[
              if (_skipped > 0)
                Text('已跳过 $_skipped 条重复记忆', style: _memoryStyle(context)),
              ConstrainedBox(
                constraints: BoxConstraints(
                  maxHeight: MediaQuery.sizeOf(context).height * .42,
                ),
                child: ListView.separated(
                  shrinkWrap: notes.length < 6,
                  primary: false,
                  itemCount: notes.length,
                  itemBuilder: (_, i) => _row(i),
                  separatorBuilder: (_, _) => const LunaGlassCardDivider(),
                ),
              ),
            ],
            if (_error case final error?)
              Padding(
                padding: const EdgeInsets.only(top: 10),
                child: Text(
                  error,
                  style: _memoryStyle(context)
                      .copyWith(color: lunaSettingsErrorColor(context)),
                ),
              ),
            const SizedBox(height: 14),
            if (_busy)
              Text('处理中…', style: _memoryStyle(context))
            else
              Wrap(
                alignment: WrapAlignment.end,
                spacing: 8,
                runSpacing: 8,
                children: notes == null
                    ? [
                        _button(
                          context,
                          _file == null ? '选择文件' : '移除文件',
                          () => _file == null
                              ? _run(_pick)
                              : setState(() {
                                  _file = null;
                                  _error = null;
                                }),
                        ),
                        _button(
                          context,
                          '智能整理',
                          () => _run(() => _preview(true)),
                        ),
                        _button(
                          context,
                          '预览',
                          () => _run(() => _preview(false)),
                          primary: true,
                        ),
                      ]
                    : [
                        _button(
                          context,
                          '返回',
                          () => setState(() => _notes = null),
                        ),
                        _button(
                          context,
                          '确认导入',
                          _selected.isEmpty
                              ? null
                              : () => Navigator.pop(context, [
                                  for (final (i, n) in notes.indexed)
                                    if (_selected.contains(i)) n,
                                ]),
                          primary: true,
                        ),
                      ],
              ),
          ],
        ),
      ),
    );
  }
}
