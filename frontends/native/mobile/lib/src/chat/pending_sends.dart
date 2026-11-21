/// Sends whose outcome is not known yet, with the draft revision each began at.
///
/// The store belongs to the app, not to a screen. A chat that is left and reopened
/// finds the identity of its unconfirmed sends, so sending the same text again
/// reconciles with the original submission instead of starting a second run.
class PendingSends {
  final Map<String, int> _revisions = {};

  /// The revision a send of [text] began at, while that send is unconfirmed.
  int? revisionFor(String machineId, int chatId, String text) =>
      _revisions[_key(machineId, chatId, text)];

  void remember(String machineId, int chatId, String text, int revision) {
    _revisions[_key(machineId, chatId, text)] = revision;
  }

  void forget(String machineId, int chatId, String text) {
    _revisions.remove(_key(machineId, chatId, text));
  }

  static String _key(String machineId, int chatId, String text) =>
      '$machineId\n$chatId\n$text';
}
