import 'package:flutter/material.dart';
import 'package:luna/theme/luna_theme.dart';

class LunaMessagePreviewBubble extends StatelessWidget {
  const LunaMessagePreviewBubble({
    super.key,
    required this.theme,
    required this.isUser,
    required this.duration,
  });

  final LunaResolvedTheme theme;
  final bool isUser;
  final Duration duration;

  @override
  Widget build(BuildContext context) {
    final fill = isUser ? theme.userBubbleColor : theme.aiBubbleColor;
    final ink = theme.isLiquidGlass
        ? LunaColors.onFill(fill)
        : isUser
        ? theme.userBubbleForeground
        : theme.aiBubbleForeground;
    return AnimatedContainer(
      key: Key(
        isUser ? 'luna_appearance_user_preview' : 'luna_appearance_ai_preview',
      ),
      duration: duration,
      curve: Curves.fastOutSlowIn,
      padding: theme.messagePadding,
      decoration: BoxDecoration(
        color: fill,
        borderRadius: BorderRadius.circular(22 * theme.bubbleScale),
        border: Border.all(
          color: LunaColors.bubbleBorder(fill, isUser: isUser),
          width: 0.6,
        ),
      ),
      child: AnimatedDefaultTextStyle(
        duration: duration,
        curve: Curves.fastOutSlowIn,
        style: TextStyle(
          color: ink,
          fontSize: theme.messageFontSize,
          height: 1.42,
          letterSpacing: 0.15,
          fontWeight: FontWeight.w400,
        ),
        child: Text(
          isUser ? '晚风好温柔' : '一起出去走走？',
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
      ),
    );
  }
}
