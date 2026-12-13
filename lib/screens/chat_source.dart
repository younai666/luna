import 'package:flutter/material.dart';
import 'package:luna/services/luna_chat_storage.dart';
import 'package:luna/theme/luna_theme.dart';
import 'package:luna/widgets/luna_chat_feed.dart';
import 'package:luna/widgets/luna_cute_controls.dart';
import 'package:luna/widgets/luna_page_route.dart';

Future<void> showChatSource(
  BuildContext context,
  String chat,
  String id, {
  required String title,
}) async {
  try {
    final rows = await LunaPrivateChatStorage.sourceWindow(chat, id);
    if (!context.mounted) return;
    if (rows.isEmpty) return showLunaToast(context, '原消息已不可用');
    await Navigator.of(context).push<void>(
      LunaGlassPageRoute<void>(
        builder: (page) => Scaffold(
          backgroundColor: LunaThemeScope.of(page).chatBackgroundColor,
          body: LunaPageBackdrop(
            isChat: true,
            adaptiveGlass: true,
            child: Stack(
              fit: StackFit.expand,
              children: [
                LunaChatFeed(
                  conversationId: chat,
                  messages: rows,
                  sourceMessageId: id,
                  suppressNextEntranceAnimation: true,
                ),
                Positioned(
                  top: MediaQuery.paddingOf(page).top + 10,
                  left: 16,
                  right: 16,
                  child: LunaGlassPageHeader(
                    title: title,
                    onBack: () => Navigator.pop(page),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  } catch (_) {
    if (context.mounted) showLunaToast(context, '无法读取原消息', isError: true);
  }
}
