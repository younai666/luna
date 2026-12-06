/// Chat maintenance callbacks registered by the active engine.
class LunaRoleChatActions {
  LunaRoleChatActions._();

  static Future<void> Function(String cardId)? clearRoleChat;
  static Future<void> Function(String cardId)? deleteRoleChat;
}
