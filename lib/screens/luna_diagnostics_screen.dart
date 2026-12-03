import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';
import 'package:luna/widgets/luna_glass_motion.dart';

class LunaDiagnosticsScreen extends StatefulWidget {
  const LunaDiagnosticsScreen({super.key});

  @override
  State<LunaDiagnosticsScreen> createState() => _LunaDiagnosticsScreenState();
}

class _LunaDiagnosticsScreenState extends State<LunaDiagnosticsScreen> {
  final _scroll = ScrollController();
  String? _category;
  LunaLogEntry? _expanded;
  bool _onlyWarnings = false;

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  @override
  void initState() {
    super.initState();
    LunaDiagnostics.prune();
  }

  Future<void> _clear(BuildContext anchor) async {
    final confirmed = await showLunaDestructiveConfirmation(
      anchor,
      title: '清空日志？',
      confirmLabel: '清空',
    );
    if (confirmed) await LunaDiagnostics.clear();
  }

  String _time(DateTime time) {
    String two(int value) => value.toString().padLeft(2, '0');
    return '${two(time.month)}-${two(time.day)}  ${two(time.hour)}:${two(time.minute)}:${two(time.second)}';
  }

  bool _exporting = false;
  static const _mediaChannel = MethodChannel('com.luna.luna/media');

  String _details(LunaLogEntry entry) => [
    '时间  ${entry.time.toIso8601String()}',
    '分类  ${entry.event.category}',
    '级别  ${entry.event.warning ? '异常' : '信息'}',
    '事件  ${entry.event.label}',
    '代码  ${entry.event.name}',
    if (entry.statusCode case final code?) 'HTTP  $code',
    if (entry.latencyMs case final ms?) '耗时  $ms ms',
  ].join('\n');

  String _asText(Iterable<LunaLogEntry> entries) =>
      entries.map(_details).join('\n\n');

  Future<void> _copyLogs(List<LunaLogEntry> visible) async {
    try {
      await Clipboard.setData(ClipboardData(text: _asText(visible)));
      if (mounted) {
        showLunaToast(context, visible.length == 1 ? '已复制该条日志' : '已复制日志');
      }
    } on PlatformException {
      if (mounted) showLunaToast(context, '无法复制日志', isError: true);
    }
  }

  Future<void> _exportLogs(List<LunaLogEntry> visible) async {
    if (_exporting) return;
    setState(() => _exporting = true);
    try {
      final result = await _mediaChannel.invokeMethod<String>(
        'exportDiagnostics',
        '${_asText(visible)}\n',
      );
      if (mounted && result != null) {
        showLunaToast(context, result == 'downloads' ? '日志已保存到下载目录' : '日志已保存');
      }
    } on Exception {
      if (mounted) showLunaToast(context, '无法导出日志', isError: true);
    } finally {
      if (mounted) setState(() => _exporting = false);
    }
  }

  Widget _action(
    BuildContext context,
    String label,
    IconData icon,
    VoidCallback? onTap,
  ) {
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    return Semantics(
      enabled: onTap != null,
      child: IgnorePointer(
        ignoring: onTap == null,
        child: LiquidGlassCircleButton(
          size: 44,
          rimIntensity: .53,
          semanticsLabel: label,
          onTap: onTap ?? () {},
          child: Icon(
            icon,
            size: 19,
            color: ink.withValues(alpha: onTap == null ? .38 : 1),
          ),
        ),
      ),
    );
  }

  Future<void> _chooseCategory(BuildContext anchor) async {
    final selected = await showLunaGlassPopup<String>(
      anchor,
      builder: (context) {
        final ink = LunaBackdropStyle.glassForegroundOf(context);
        return Dialog(
          backgroundColor: Colors.transparent,
          elevation: 0,
          child: LiquidGlassCard(
            borderRadius: 24,
            fillOpacity: .88,
            child: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (final category in [
                    '',
                    ...LunaEvent.values.map((event) => event.category).toSet(),
                  ])
                    LunaSettingsRow(
                      icon: (_) => Icon(
                        category == (_category ?? '')
                            ? Icons.check_rounded
                            : Icons.label_outline,
                        size: 18,
                        color: ink,
                      ),
                      title: category.isEmpty ? '全部分类' : category,
                      showChevron: false,
                      onTap: () => Navigator.pop(context, category),
                    ),
                ],
              ),
            ),
          ),
        );
      },
    );
    if (mounted && selected != null) {
      setState(() {
        _category = selected.isEmpty ? null : selected;
        _expanded = null;
      });
    }
  }

  Widget _toolbar(List<LunaLogEntry> all, List<LunaLogEntry> visible) =>
      LayoutBuilder(
        builder: (context, constraints) {
          final ink = LunaBackdropStyle.glassForegroundOf(context);
          final filters = Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: [
              SizedBox(
                width: 142,
                child: LunaSlidingLiquidSegment(
                  labels: const ['全部', '异常'],
                  selectedIndex: _onlyWarnings ? 1 : 0,
                  accent: ink,
                  height: 44,
                  fontSize: 14,
                  onSelected: (index) {
                    if (_onlyWarnings == (index == 1)) return;
                    HapticFeedback.selectionClick();
                    setState(() {
                      _onlyWarnings = index == 1;
                      _expanded = null;
                    });
                  },
                ),
              ),
              const SizedBox(width: 8),
              Flexible(
                child: LiquidGlassCard(
                  borderRadius: 22,
                  child: TextButton.icon(
                    onPressed: () => _chooseCategory(context),
                    style: TextButton.styleFrom(
                      foregroundColor: ink,
                      minimumSize: const Size(0, 44),
                    ),
                    icon: const Icon(Icons.filter_list_rounded, size: 18),
                    label: Text(
                      _category ?? '全部分类',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ),
              ),
            ],
          );
          final actions = Wrap(
            spacing: 8,
            children: [
              _action(
                context,
                '复制当前日志',
                Icons.copy_rounded,
                visible.isEmpty ? null : () => _copyLogs(visible),
              ),
              _action(
                context,
                '下载日志',
                Icons.download_rounded,
                visible.isEmpty || _exporting
                    ? null
                    : () => _exportLogs(visible),
              ),
              _action(
                context,
                '清空日志',
                Icons.delete_outline_rounded,
                all.isEmpty ? null : () => _clear(context),
              ),
            ],
          );
          return Padding(
            padding: const EdgeInsets.only(bottom: 14),
            child: constraints.maxWidth >= 420
                ? Row(
                    children: [
                      Expanded(child: filters),
                      const SizedBox(width: 16),
                      actions,
                    ],
                  )
                : Column(
                    crossAxisAlignment: CrossAxisAlignment.end,
                    children: [filters, const SizedBox(height: 8), actions],
                  ),
          );
        },
      );

  Widget _entry(BuildContext context, LunaLogEntry entry) {
    final ink = LunaBackdropStyle.glassForegroundOf(context);
    final open = _expanded == entry;
    final muted = ink.withValues(alpha: .68);
    return LiquidGlassCard(
      borderRadius: 22,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Semantics(
            expanded: open,
            child: LunaSettingsRow(
              icon: (color) => Icon(
                entry.event.warning
                    ? Icons.error_outline_rounded
                    : Icons.circle,
                size: entry.event.warning ? 17 : 7,
                color: entry.event.warning ? color : muted,
              ),
              title: entry.event.label,
              trailingText: _time(entry.time),
              onTap: () => setState(() => _expanded = open ? null : entry),
            ),
          ),
          LunaGlassReveal(
            child: open
                ? Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      const LunaGlassCardDivider(indent: 18),
                      Padding(
                        padding: const EdgeInsets.fromLTRB(18, 12, 18, 4),
                        child: Text(
                          _details(entry),
                          style: TextStyle(color: ink, height: 1.5),
                        ),
                      ),
                      Align(
                        alignment: Alignment.centerRight,
                        child: TextButton.icon(
                          onPressed: () => _copyLogs([entry]),
                          style: TextButton.styleFrom(foregroundColor: ink),
                          icon: const Icon(Icons.copy_rounded, size: 16),
                          label: const Text('复制本条'),
                        ),
                      ),
                    ],
                  )
                : null,
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: LunaDiagnostics.entries,
    builder: (context, entries, _) {
      final visible = entries
          .where(
            (entry) =>
                (!_onlyWarnings || entry.event.warning) &&
                (_category == null || entry.event.category == _category),
          )
          .toList();
      return LunaSettingsPage.slivers(
        screenKey: const Key('luna_diagnostics'),
        controller: _scroll,
        adaptiveGlass: true,
        header: LunaGlassPageHeader(
          title: '全局日志',
          onBack: () => Navigator.maybePop(context),
        ),
        slivers: [
          SliverToBoxAdapter(child: _toolbar(entries, visible)),
          if (visible.isEmpty)
            SliverToBoxAdapter(
              child: Builder(
                builder: (context) => Padding(
                  padding: const EdgeInsets.only(top: 30),
                  child: Text(
                    _onlyWarnings ? '暂无异常' : '暂无日志',
                    textAlign: TextAlign.center,
                    style: TextStyle(
                      color: LunaBackdropStyle.pageForegroundOf(context),
                    ),
                  ),
                ),
              ),
            ),
          SliverList.separated(
            itemCount: visible.length,
            itemBuilder: (context, index) => KeyedSubtree(
              key: ValueKey((visible[index], index)),
              child: _entry(context, visible[index]),
            ),
            separatorBuilder: (_, _) => const SizedBox(height: 8),
          ),
        ],
      );
    },
  );
}
