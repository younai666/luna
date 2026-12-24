import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/memory/memory_editor_sheet.dart';
import 'package:luna/screens/memory/memory_style.dart';
import 'package:luna/services/luna_rust_bridge.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_glass_motion.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

const _mediaChannel = MethodChannel('com.luna.luna/media');

class MemoryImportPanel extends StatefulWidget {
  const MemoryImportPanel(this.vault, {super.key});
  final CharacterMemoryVaultDto vault;

  @override
  State<MemoryImportPanel> createState() => _MemoryImportPanelState();
}

class _MemoryImportPanelState extends State<MemoryImportPanel> {
  final _text = TextEditingController();
  final _selected = <int>{};
  List<PortableMemory>? _notes;
  int _skipped = 0;
  bool _busy = false;
  bool _cancelled = false;
  int? _activeRequestId;
  String? _error;
  String? _fileContent;
  String? _fileName;

  @override
  void dispose() {
    _cancelActive();
    _text.dispose();
    super.dispose();
  }

  void _cancelActive() {
    final reqId = _activeRequestId;
    if (reqId != null) {
      _activeRequestId = null;
      LunaRustBridge.cancelRequest(reqId);
    }
  }

  Future<void> _run(Future<void> Function() task) async {
    FocusScope.of(context).unfocus();
    setState(() {
      _busy = true;
      _cancelled = false;
      _error = null;
    });
    try {
      await task();
    } catch (e) {
      if (!_cancelled) {
        _error = e is String
            ? e
            : e is FormatException
            ? '请选择 UTF-8 文本文件'
            : '无法读取记忆，请检查文件或模型配置';
      }
    } finally {
      _activeRequestId = null;
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _pick() async {
    final path = await _mediaChannel.invokeMethod<String>(
      'pickCharacterCardFile',
    );
    if (path == null) return;
    final file = File(path);
    try {
      if (await file.length() > 16 * 1024 * 1024) throw '文件超过 16 MB';
      final content = await file.readAsString();
      _fileContent = content;
      _fileName = path.split(RegExp(r'[/\\]')).last;
    } finally {
      if (await file.exists()) await file.delete();
    }
    if (mounted) await _preview(false);
  }

  Future<void> _startSmartPreview() async {
    final source = _fileContent ?? _text.text;
    if (source.trim().isEmpty) {
      setState(() => _error = '请先粘贴记忆或选择文件');
      return;
    }
    final ok = await showMemoryChoice<bool>(
      context,
      '将资料发送至当前文本模型整理，可能产生费用。',
      {true: '继续整理', false: '取消'},
    );
    if (ok != true || !mounted) return;
    await _run(() => _preview(true));
  }

  Future<void> _preview(bool smart) async {
    final source = _fileContent ?? _text.text;
    if (source.trim().isEmpty) {
      throw '请先粘贴记忆或选择文件';
    }
    if (smart) {
      _activeRequestId = LunaRustBridge.beginRequest();
    }
    final result = await previewMemories(
      cardId: widget.vault.cardId,
      source: source,
      smart: smart,
    );
    if (_cancelled || !mounted) return;
    if (result.entries.isEmpty) {
      throw '已跳过 ${result.skipped} 条重复记忆';
    }
    _skipped = result.skipped;
    _notes = result.entries.toList();
    _selected.clear();
    final today = memoryLocalDay();
    for (final (i, n) in _notes!.indexed) {
      if (n.conflict != null ||
          (n.expiresOn != null && n.expiresOn!.compareTo(today) < 0)) {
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
    final result = await showLunaGlassPopup<MemoryEditResult>(
      context,
      builder: (_) => MemoryEditorDialog(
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

  Widget _row(int i, String today) {
    final n = _notes![i];
    final selected = _selected.contains(i);
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final muted = memoryMuted(context);
    final bool expired =
        n.expiresOn != null && n.expiresOn!.compareTo(today) < 0;

    return Row(
      children: [
        Semantics(
          checked: selected,
          label: '选择第 ${i + 1} 条',
          child: prism.PressSurface(
            fill: Colors.transparent,
            shape: prism.AppShape.full,
            padding: const EdgeInsets.all(10),
            onPressed: () {
              HapticFeedback.selectionClick();
              setState(() {
                if (selected) {
                  _selected.remove(i);
                } else {
                  _selected.add(i);
                }
              });
            },
            child: selected
                ? const prism.SelectionBadge(size: 21)
                : SizedBox.square(
                    dimension: 21,
                    child: DecoratedBox(
                      decoration: BoxDecoration(
                        shape: BoxShape.circle,
                        border: Border.all(color: muted, width: 1.4),
                      ),
                    ),
                  ),
          ),
        ),
        Expanded(
          child: prism.PressSurface(
            fill: Colors.transparent,
            shape: prism.AppShape.all(prism.AppCorner.md),
            inkColor: ink,
            padding: const EdgeInsets.symmetric(vertical: 11, horizontal: 4),
            onPressed: () => _edit(i),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  '${expired
                      ? '已过期 · '
                      : n.archived
                      ? '已归档 · '
                      : ''}${n.content}',
                  style: memoryBodyStyle(context),
                ),
                if (n.conflict case final old?)
                  Text(
                    old.startsWith('角色设定') ? old : '同主题：$old',
                    style: memoryBodyStyle(
                      context,
                    ).copyWith(color: muted, fontSize: 13.5),
                  ),
              ],
            ),
          ),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final notes = _notes;
    final muted = memoryMuted(context);
    final today = memoryLocalDay();
    final bool allSelected =
        notes != null && notes.isNotEmpty && _selected.length == notes.length;

    return memoryDialog(
      context,
      SingleChildScrollView(
        padding: const EdgeInsets.all(18),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Expanded(
                  child: Text(
                    notes == null
                        ? '导入记忆'
                        : '已选 ${_selected.length} / ${notes.length} 条',
                    style: memorySectionStyle(context),
                  ),
                ),
                if (notes != null && notes.isNotEmpty)
                  prism.PressSurface(
                    fill: Colors.transparent,
                    shape: prism.AppShape.full,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 10,
                      vertical: 5,
                    ),
                    onPressed: () {
                      HapticFeedback.selectionClick();
                      setState(() {
                        if (allSelected) {
                          _selected.clear();
                        } else {
                          _selected.addAll(
                            Iterable<int>.generate(notes.length),
                          );
                        }
                      });
                    },
                    child: Text(
                      allSelected ? '取消全选' : '全选',
                      style: TextStyle(
                        color: muted,
                        fontSize: 13,
                        fontWeight: FontWeight.w500,
                      ),
                    ),
                  ),
              ],
            ),
            const SizedBox(height: 14),
            if (notes == null) ...[
              if (_fileContent == null)
                TextField(
                  controller: _text,
                  readOnly: _busy,
                  contextMenuBuilder: buildLunaTextMenu,
                  minLines: 4,
                  maxLines: 7,
                  style: memoryBodyStyle(context),
                  decoration: LunaSurface.inputDecoration(
                    context,
                    hintText: '粘贴记忆内容…',
                    hintStyle: memoryBodyStyle(context).copyWith(color: muted),
                  ),
                )
              else
                LunaSurface(
                  borderRadius: prism.AppCorner.lg,
                  padding: const EdgeInsets.symmetric(
                    horizontal: 14,
                    vertical: 12,
                  ),
                  child: Text(
                    _fileName?.isNotEmpty == true ? _fileName! : '已选择文件',
                    style: memoryBodyStyle(context),
                  ),
                ),
            ] else ...[
              if (_skipped > 0)
                Padding(
                  padding: const EdgeInsets.only(bottom: 8),
                  child: Text(
                    '已跳过 $_skipped 条重复记忆',
                    style: memoryBodyStyle(
                      context,
                    ).copyWith(color: muted, fontSize: 13.5),
                  ),
                ),
              ConstrainedBox(
                constraints: BoxConstraints(
                  maxHeight: MediaQuery.sizeOf(context).height * .42,
                ),
                child: ListView.separated(
                  shrinkWrap: notes.length < 6,
                  primary: false,
                  itemCount: notes.length,
                  itemBuilder: (_, i) => _row(i, today),
                  separatorBuilder: (_, _) => const LunaGlassCardDivider(),
                ),
              ),
            ],
            if (_error case final error?)
              Padding(
                padding: const EdgeInsets.only(top: 10),
                child: Text(
                  error,
                  style: memoryBodyStyle(
                    context,
                  ).copyWith(color: lunaSettingsErrorColor(context)),
                ),
              ),
            const SizedBox(height: 14),
            if (_busy)
              Row(
                children: [
                  SizedBox.square(
                    dimension: 16,
                    child: CircularProgressIndicator(
                      strokeWidth: 1.6,
                      color: muted,
                    ),
                  ),
                  const SizedBox(width: 10),
                  Expanded(child: Text('处理中…', style: memoryBodyStyle(context))),
                  memoryActionButton(context, '取消', () {
                    _cancelled = true;
                    _cancelActive();
                    setState(() => _busy = false);
                  }),
                ],
              )
            else
              Wrap(
                alignment: WrapAlignment.end,
                spacing: 8,
                runSpacing: 8,
                children: notes == null
                    ? [
                        memoryActionButton(
                          context,
                          _fileContent == null ? '选择文件' : '移除文件',
                          () => _fileContent == null
                              ? _run(_pick)
                              : setState(() {
                                  _fileContent = null;
                                  _fileName = null;
                                  _error = null;
                                }),
                        ),
                        memoryActionButton(
                          context,
                          '智能整理',
                          _startSmartPreview,
                        ),
                        memoryActionButton(
                          context,
                          '预览',
                          () => _run(() => _preview(false)),
                          primary: true,
                        ),
                      ]
                    : [
                        memoryActionButton(
                          context,
                          '返回',
                          () => setState(() => _notes = null),
                        ),
                        memoryActionButton(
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
