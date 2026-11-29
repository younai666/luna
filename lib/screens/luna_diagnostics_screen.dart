import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:luna/services/luna_diagnostics.dart';
import 'package:luna/widgets/liquid_glass_surface.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_destructive_confirmation.dart';

class LunaDiagnosticsScreen extends StatefulWidget {
  const LunaDiagnosticsScreen({super.key});

  @override
  State<LunaDiagnosticsScreen> createState() => _LunaDiagnosticsScreenState();
}

class _LunaDiagnosticsScreenState extends State<LunaDiagnosticsScreen> {
  bool _onlyWarnings = false;

  @override
  void initState() {
    super.initState();
    LunaDiagnostics.prune();
  }

  Future<void> _clear() async {
    final confirmed = await showLunaDestructiveConfirmation(
      context,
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

  String _asText(Iterable<LunaLogEntry> entries) => entries
      .map(
        (entry) =>
            '${_time(entry.time)}  ${entry.event.category} · ${entry.event.label}',
      )
      .join('\n');

  Future<void> _copyLogs(List<LunaLogEntry> visible) async {
    await Clipboard.setData(ClipboardData(text: _asText(visible)));
    if (mounted) showLunaToast(context, '已复制日志');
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

  Widget _action(String label, IconData icon, VoidCallback? onTap) {
    return Semantics(
      enabled: onTap != null,
      child: Opacity(
        opacity: onTap == null ? .35 : 1,
        child: LiquidGlassCircleButton(
          size: 44,
          rimIntensity: .53,
          semanticsLabel: label,
          onTap: onTap ?? () {},
          child: Icon(icon, size: 19, color: Colors.white),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final top = MediaQuery.paddingOf(context).top;
    return Scaffold(
      body: Stack(
        children: [
          SafeArea(
            top: false,
            child: Padding(
              padding: EdgeInsets.fromLTRB(16, top + 70, 16, 0),
              child: ValueListenableBuilder(
                valueListenable: LunaDiagnostics.entries,
                builder: (context, entries, _) {
                  final visible = _onlyWarnings
                      ? entries.where((entry) => entry.event.warning).toList()
                      : entries;
                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Wrap(
                        spacing: 8,
                        runSpacing: 8,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          SizedBox(
                            width: 142,
                            child: LunaSlidingLiquidSegment(
                              labels: const ['全部', '异常'],
                              selectedIndex: _onlyWarnings ? 1 : 0,
                              accent: Colors.white,
                              height: 44,
                              fontSize: 14,
                              onSelected: (index) {
                                if (_onlyWarnings == (index == 1)) return;
                                HapticFeedback.selectionClick();
                                setState(() => _onlyWarnings = index == 1);
                              },
                            ),
                          ),
                          _action(
                            '复制当前日志',
                            Icons.copy_rounded,
                            visible.isEmpty ? null : () => _copyLogs(visible),
                          ),
                          _action(
                            '下载日志',
                            Icons.download_rounded,
                            visible.isEmpty || _exporting
                                ? null
                                : () => _exportLogs(visible),
                          ),
                          _action(
                            '清空日志',
                            Icons.delete_outline_rounded,
                            entries.isEmpty ? null : _clear,
                          ),
                        ],
                      ),
                      const SizedBox(height: 12),
                      Expanded(
                        child: visible.isEmpty
                            ? Center(
                                child: Text(_onlyWarnings ? '暂无异常' : '暂无日志'),
                              )
                            : ListView.separated(
                                padding: const EdgeInsets.only(bottom: 16),
                                itemCount: visible.length,
                                separatorBuilder: (_, _) => const Divider(
                                  height: 1,
                                  color: Colors.white12,
                                ),
                                itemBuilder: (_, index) {
                                  final entry = visible[index];
                                  return ListTile(
                                    contentPadding: EdgeInsets.zero,
                                    dense: true,
                                    leading: Icon(
                                      entry.event.warning
                                          ? Icons.error_outline_rounded
                                          : Icons.circle,
                                      size: entry.event.warning ? 16 : 8,
                                      color: entry.event.warning
                                          ? const Color(0xFFFFBD83)
                                          : Colors.white38,
                                    ),
                                    title: Text(entry.event.label),
                                    subtitle: Text(
                                      '${_time(entry.time)}  ·  ${entry.event.category}',
                                    ),
                                  );
                                },
                              ),
                      ),
                    ],
                  );
                },
              ),
            ),
          ),
          Align(
            alignment: Alignment.topCenter,
            child: LunaGlassPageHeader(
              title: '全局日志',
              onBack: () => Navigator.maybePop(context),
            ),
          ),
        ],
      ),
    );
  }
}
