import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../rust/api.dart' as api;
import 'phone_settings_shell.dart';
import 'phone_preferences.dart';
import 'settings_widgets.dart';

String? savedMemoryScopeLabel(api.SavedMemoryRow record) =>
    switch ((record.kind, record.scope)) {
      ('Fact' || 'Preference' || 'Lesson' || 'Decision', 'This chat') =>
        'This chat',
      ('Fact' || 'Preference' || 'Lesson' || 'Decision', 'This project') =>
        'This project',
      _ => null,
    };

class MemoryRecordEditor extends StatefulWidget {
  const MemoryRecordEditor({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.chatId,
    required this.record,
  });

  final KantoBridge bridge;
  final String machineId;
  final int chatId;
  final api.SavedMemoryRow record;

  @override
  State<MemoryRecordEditor> createState() => _MemoryRecordEditorState();
}

class _MemoryRecordEditorState extends State<MemoryRecordEditor> {
  late final _title = TextEditingController(text: widget.record.title)
    ..addListener(_edited);
  late final _content = TextEditingController(text: widget.record.content)
    ..addListener(_edited);
  final _feedback = PhoneSettingsFeedback();
  bool _saving = false;
  bool _missingText = false;

  bool get _dirty =>
      _title.text != widget.record.title ||
      _content.text != widget.record.content;
  bool get _composing => [_title, _content].any(
    (controller) =>
        controller.value.composing.isValid &&
        !controller.value.composing.isCollapsed,
  );

  void _edited() => setState(() {});

  void _textChanged(String _) {
    _feedback.clear();
    if (_missingText) setState(() => _missingText = false);
  }

  @override
  void dispose() {
    _feedback.clear();
    _title.dispose();
    _content.dispose();
    super.dispose();
  }

  Future<bool> _confirm({required bool delete}) async =>
      await showModalBottomSheet<bool>(
        context: context,
        useSafeArea: true,
        backgroundColor: phoneSettingsBackground(context),
        builder: (context) => Padding(
          padding: const EdgeInsets.all(20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(
                delete ? 'Delete this memory?' : 'Discard changes?',
                style: const TextStyle(
                  fontSize: 16,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(height: 12),
              Text(
                delete
                    ? 'Past chats are not changed.'
                    : 'Your edits will be lost.',
              ),
              const SizedBox(height: 16),
              OutlinedButton(
                onPressed: () => Navigator.pop(context, false),
                child: const Text('Cancel'),
              ),
              TextButton(
                onPressed: () => Navigator.pop(context, true),
                child: Text(delete ? 'Delete' : 'Discard'),
              ),
            ],
          ),
        ),
      ) ??
      false;

  Future<void> _close() async {
    if (_saving || _composing) return;
    _feedback.clear();
    if (_dirty && !await _confirm(delete: false)) return;
    if (mounted) Navigator.pop(context, false);
  }

  void _discard() {
    _title.text = widget.record.title;
    _content.text = widget.record.content;
    _textChanged('');
  }

  Future<void> _save({bool delete = false}) async {
    if (_saving || _composing) return;
    final finish = _feedback.begin(context, aboveSheet: true);
    if (delete) {
      if (!await _confirm(delete: true) || !mounted) return;
    } else if (_title.text.trim().isEmpty || _content.text.trim().isEmpty) {
      setState(() => _missingText = true);
      return;
    }
    setState(() {
      _saving = true;
      _missingText = false;
    });
    try {
      await widget.bridge.saveSavedMemory(
        machineId: widget.machineId,
        chatId: widget.chatId,
        record: widget.record,
        title: _title.text,
        content: _content.text,
        delete: delete,
      );
      if (mounted) Navigator.pop(context, true);
    } catch (_) {
      if (!mounted) return;
      setState(() => _saving = false);
      finish("Couldn't save. Try again.");
    }
  }

  @override
  Widget build(BuildContext context) {
    final record = widget.record;
    final scopeLabel = savedMemoryScopeLabel(record);
    final colors = KantoColors.of(context);
    return PopScope(
      canPop: !_dirty && !_saving && !_composing,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) _close();
      },
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(12, 6, 4, 6),
            child: Row(
              children: [
                const Expanded(
                  child: Text(
                    'Saved memory',
                    style: TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
                  ),
                ),
                IconButton(
                  tooltip: 'Close',
                  onPressed: _saving || _composing ? null : _close,
                  icon: const Icon(Icons.close, size: 20),
                ),
              ],
            ),
          ),
          Expanded(
            child: SingleChildScrollView(
              padding: EdgeInsets.fromLTRB(
                12,
                0,
                12,
                24 + MediaQuery.viewInsetsOf(context).bottom,
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  if (scopeLabel != null) SettingsNote(scopeLabel),
                  if (record.folder.isNotEmpty)
                    SettingsFact(label: 'Folder', value: record.folder),
                  const SizedBox(height: 12),
                  TextField(
                    controller: _title,
                    onChanged: _textChanged,
                    enabled: !_saving,
                    decoration: const InputDecoration(
                      labelText: 'Title',
                      border: OutlineInputBorder(),
                    ),
                  ),
                  const SizedBox(height: 16),
                  TextField(
                    controller: _content,
                    onChanged: _textChanged,
                    enabled: !_saving,
                    minLines: 8,
                    maxLines: 16,
                    decoration: const InputDecoration(
                      labelText: 'Memory',
                      border: OutlineInputBorder(),
                    ),
                  ),
                  if (record.sources.isNotEmpty) ...[
                    const SizedBox(height: 16),
                    const SettingsSectionTitle('Sources'),
                    for (final source in record.sources) SelectableText(source),
                  ],
                  if (record.updatedAt.isNotEmpty)
                    SettingsFact(label: 'Updated', value: record.updatedAt),
                  const SettingsNote('Past chats are never changed.'),
                  if (_missingText)
                    const SettingsNote(
                      'Enter a title and content.',
                      isError: true,
                    ),
                  OverflowBar(
                    alignment: MainAxisAlignment.end,
                    spacing: 8,
                    overflowSpacing: 8,
                    children: [
                      TextButton(
                        style: TextButton.styleFrom(
                          foregroundColor: colors.danger,
                        ),
                        onPressed: _saving || _composing
                            ? null
                            : () => _save(delete: true),
                        child: const Text('Delete'),
                      ),
                      OutlinedButton(
                        onPressed: !_dirty || _saving || _composing
                            ? null
                            : _discard,
                        child: const Text('Discard'),
                      ),
                      FilledButton(
                        onPressed: !_dirty || _saving || _composing
                            ? null
                            : _save,
                        child: Text(_saving ? 'Saving…' : 'Save'),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}
