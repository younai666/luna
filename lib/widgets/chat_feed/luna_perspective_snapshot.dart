part of '../luna_chat_feed.dart';

// Draw from the feed on every rebuild. No retained bitmap, gallery entry,
// offscreen route or copied transcript survives a withdrawal.
class _PerspectiveSnapshot extends StatelessWidget {
  const _PerspectiveSnapshot({
    super.key,
    required this.rows,
    required this.width,
  });

  final List<LunaChatMessage> rows;
  final double width;

  @override
  Widget build(BuildContext context) {
    final theme = LunaThemeScope.of(context);
    return Container(
      width: width,
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
      decoration: BoxDecoration(
        color: theme.chatBackgroundColor,
        borderRadius: BorderRadius.circular(19),
        border: Border.all(
          color: theme.prismScheme.outlineVariant.withValues(alpha: .5),
        ),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          for (final (index, row) in rows.indexed)
            Align(
              alignment: row.isUser
                  ? Alignment.centerLeft
                  : Alignment.centerRight,
              child: Container(
                constraints: BoxConstraints(maxWidth: width * .73),
                margin: const EdgeInsets.symmetric(vertical: 3),
                padding:
                    const EdgeInsets.symmetric(horizontal: 11, vertical: 7) *
                    theme.bubbleScale,
                decoration: BoxDecoration(
                  color: row.isUser
                      ? theme.userBubbleColor
                      : theme.aiBubbleColor,
                  borderRadius:
                      _LunaFeedRows._bubbleRadius(
                        isUser: !row.isUser,
                        joinsPrevious:
                            index > 0 && rows[index - 1].isUser == row.isUser,
                        joinsNext:
                            index + 1 < rows.length &&
                            rows[index + 1].isUser == row.isUser,
                      ) *
                      (.68 * theme.bubbleScale),
                ),
                child: Text(
                  row.text,
                  style: TextStyle(
                    fontSize: 13 * theme.messageScale,
                    height: 1.35,
                    color: row.isUser
                        ? theme.userBubbleForeground
                        : theme.aiBubbleForeground,
                  ),
                ),
              ),
            ),
        ],
      ),
    );
  }
}
