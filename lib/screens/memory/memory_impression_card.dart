import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'package:luna/screens/memory/memory_style.dart';
import 'package:luna/src/rust/api/character_memory.dart';
import 'package:luna/theme/luna_prism.dart' as prism;
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_icons.dart';
import 'package:luna/widgets/luna_surface.dart';
import 'package:luna/widgets/luna_text_menu.dart';

class MemoryImpressionCard extends StatelessWidget {
  const MemoryImpressionCard({
    super.key,
    required this.cardKey,
    required this.editButtonKey,
    required this.refreshButtonKey,
    required this.vault,
    required this.loadFailed,
    required this.busy,
    required this.refreshing,
    required this.canRefresh,
    required this.onRetry,
    required this.onEdit,
    required this.onRefresh,
  });

  final Key cardKey;
  final Key editButtonKey;
  final Key refreshButtonKey;
  final CharacterMemoryVaultDto? vault;
  final bool loadFailed;
  final bool busy;
  final bool refreshing;
  final bool canRefresh;
  final VoidCallback onRetry;
  final VoidCallback onEdit;
  final VoidCallback onRefresh;

  @override
  Widget build(BuildContext context) {
    final CharacterMemoryVaultDto? vault = this.vault;
    final String summary = vault?.summary.trim() ?? '';
    final Color ink = LunaBackdropStyle.glassForegroundOf(context);
    final Color muted = memoryMuted(context);

    return LunaSurface(
      key: cardKey,
      borderRadius: prism.AppCorner.xl,
      rimIntensity: 0.62,
      frostStrength: 0.40,
      rimAngleRad: -0.40,
      padding: const EdgeInsets.fromLTRB(18, 10, 10, 14),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(child: Text('核心印象', style: memorySectionStyle(context))),
              IconButton(
                key: editButtonKey,
                tooltip: '编辑核心印象',
                onPressed: vault == null || busy ? null : onEdit,
                icon: LunaGlyph.newChat(size: 17, color: muted),
              ),
              IconButton(
                key: refreshButtonKey,
                tooltip: '刷新核心印象',
                onPressed: vault == null || busy || !canRefresh
                    ? null
                    : () {
                        HapticFeedback.selectionClick();
                        onRefresh();
                      },
                icon: refreshing
                    ? SizedBox.square(
                        dimension: 17,
                        child: CircularProgressIndicator(
                          strokeWidth: 1.6,
                          color: ink,
                          semanticsLabel: '正在整理核心印象',
                        ),
                      )
                    : LunaGlyph.refresh(size: 17, color: muted),
              ),
            ],
          ),
          if (loadFailed) ...[
            Text('无法读取角色记忆', style: memoryBodyStyle(context)),
            TextButton(
              onPressed: onRetry,
              style: TextButton.styleFrom(foregroundColor: ink),
              child: const Text('重试'),
            ),
          ] else if (vault == null)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 6),
              child: SizedBox.square(
                dimension: 18,
                child: CircularProgressIndicator(
                  semanticsLabel: '正在读取角色记忆',
                  color: muted,
                  strokeWidth: 1.6,
                ),
              ),
            )
          else ...[
            Padding(
              padding: const EdgeInsets.only(right: 8),
              child: summary.isEmpty
                  ? Text('暂无核心印象', style: TextStyle(color: muted))
                  : SelectableText(
                      summary,
                      contextMenuBuilder: buildLunaTextMenu,
                      style: memoryBodyStyle(context),
                    ),
            ),
            Padding(
              padding: const EdgeInsets.only(top: 7, right: 8),
              child: Text(
                memoryImpressionCount(summary, vault.impressionLimit),
                style: TextStyle(color: muted, fontSize: 12),
              ),
            ),
          ],
        ],
      ),
    );
  }
}
