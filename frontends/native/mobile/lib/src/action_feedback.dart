/// Only known stale-action messages may pass through to the user. In
/// particular, never display a raw StateError or bridge error.
enum StaleAction implements Exception {
  machine('Machine changed.'),
  shortcuts('Shortcut page changed.'),
  draft('The draft changed. Reopen the chat.');

  const StaleAction(this.message);
  final String message;

  static String? messageFor(Object error) {
    if (error is StaleAction) return error.message;
    final text = error is StateError ? error.message : error;
    return switch (text) {
      'Machine changed' || 'Machine changed.' => machine.message,
      'Shortcut page changed' || 'Shortcut page changed.' => shortcuts.message,
      'The draft changed. Reopen the chat.' => draft.message,
      _ => null,
    };
  }
}
