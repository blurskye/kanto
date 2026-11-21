import 'package:flutter/material.dart';

import 'phone_settings_dropdown.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../rust/api.dart' as api;
import 'phone_settings_shell.dart';
import 'phone_settings_detail.dart' show SettingsRead;
import 'memory_record_editor.dart';
import 'settings_widgets.dart';

/// Records are scoped by the backend to a chat, its project and the signed-in
/// user. The chat picker makes that context explicit instead of inventing one.
class SavedMemoriesPage extends StatefulWidget {
  const SavedMemoriesPage({
    super.key,
    required this.bridge,
    required this.machineId,
  });
  final KantoBridge bridge;
  final String machineId;

  @override
  State<SavedMemoriesPage> createState() => _SavedMemoriesPageState();
}

class _SavedMemoriesPageState extends State<SavedMemoriesPage> {
  final _chats = SettingsRead<List<api.ChatSummary>>();
  final _pages = SettingsRead<api.SavedMemoriesPage>();
  final _query = TextEditingController();
  final _records = <api.SavedMemoryRow>[];
  int? _chatId;
  int _resource = 0;
  String _searched = '';
  bool _searching = false, _more = false;

  @override
  void initState() {
    super.initState();
    _loadChats();
  }

  @override
  void didUpdateWidget(SavedMemoriesPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _chats.cancel(clear: true);
      _resetChat(null);
      _loadChats();
    }
  }

  @override
  void dispose() {
    _chats.cancel();
    _pages.cancel();
    _query.dispose();
    super.dispose();
  }

  void _resetChat(int? id) {
    _resource++;
    _pages.cancel(clear: true);
    _chatId = id;
    _records.clear();
    _searched = '';
    _searching = false;
    _more = false;
  }

  void _loadChats() {
    final bridge = widget.bridge;
    final machineId = widget.machineId;
    _chats.load(
      () async {
        final groups = await bridge.listChats(machineId);
        return [for (final group in groups) ...group.chats];
      },
      () {
        setState(() => _chatId = _chats.value!.firstOrNull?.id);
        _search();
      },
    );
  }

  void _search({bool append = false}) {
    final chatId = _chatId;
    if (chatId == null) return;
    final bridge = widget.bridge;
    final machineId = widget.machineId;
    final query = append ? _searched : _query.text.trim();
    final after = append ? _records.lastOrNull?.id : null;
    setState(() => _searching = true);
    _pages.load(
      () => bridge.savedMemories(
        machineId: machineId,
        chatId: chatId,
        query: query,
        after: after,
      ),
      () {
        final page = _pages.value!;
        setState(() {
          if (!append) _records.clear();
          _records.addAll(page.records);
          _more = page.more;
          _searched = query;
          _searching = false;
        });
      },
    );
  }

  Future<void> _open(api.SavedMemoryRow record) async {
    final resource = _resource;
    final bridge = widget.bridge;
    final machineId = widget.machineId;
    final chatId = _chatId!;
    final changed = await showModalBottomSheet<bool>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      isDismissible: false,
      enableDrag: false,
      backgroundColor: phoneSettingsBackground(context),
      builder: (context) => FractionallySizedBox(
        heightFactor: .9,
        child: MemoryRecordEditor(
          bridge: bridge,
          machineId: machineId,
          chatId: chatId,
          record: record,
        ),
      ),
    );
    if (changed == true && mounted && resource == _resource) _search();
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final chats = _chats.value;
    return Scaffold(
      backgroundColor: phoneSettingsBackground(context),
      appBar: const PhoneSettingsHeader(title: 'Saved memories'),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.fromLTRB(12, 14, 12, 24),
          children: [
            if (chats?.isNotEmpty == true) ...[
              PhoneSettingsDropdown<int>(
                key: ValueKey(_chatId),
                initialValue: _chatId,
                title: 'Chat',
                items: [
                  for (final chat in chats!)
                    DropdownMenuItem(
                      value: chat.id,
                      child: Text(chat.title, overflow: TextOverflow.ellipsis),
                    ),
                ],
                onChanged: (id) {
                  if (id == _chatId) return;
                  setState(() => _resetChat(id));
                  _search();
                },
              ),
              const SizedBox(height: 16),
              TextField(
                controller: _query,
                textInputAction: TextInputAction.search,
                onSubmitted: (_) => _search(),
                decoration: InputDecoration(
                  hintText: 'Search memories',
                  prefixIcon: const Icon(Icons.search, size: 18),
                  suffixIcon: IconButton(
                    tooltip: 'Search memories',
                    onPressed: _search,
                    icon: const Icon(Icons.arrow_forward, size: 18),
                  ),
                  border: const OutlineInputBorder(),
                ),
              ),
              const SizedBox(height: 16),
            ],
            if (chats?.isEmpty == true)
              const SettingsNote('Open a chat to browse its saved memories.'),
            if (_pages.value != null && _records.isEmpty)
              SettingsNote(
                _searched.isEmpty
                    ? 'Nothing saved yet.'
                    : 'No memories match.',
              ),
            if (_records.isNotEmpty)
              PhoneSettingsCard(
                iconRows: true,
                children: [
                  for (final record in _records)
                    ListTile(
                      leading: const Icon(Icons.psychology_outlined, size: 20),
                      title: Text(
                        record.title,
                        style: const TextStyle(fontSize: 14),
                      ),
                      subtitle: switch (savedMemoryScopeLabel(record)) {
                        final label? => Text(
                          label,
                          style: TextStyle(
                            color: colors.textMuted,
                            fontSize: 12,
                          ),
                        ),
                        null => null,
                      },
                      trailing: const Icon(Icons.chevron_right, size: 18),
                      onTap: () => _open(record),
                    ),
                ],
              ),
            if (_more)
              TextButton(
                onPressed: _searching ? null : () => _search(append: true),
                child: const Text('More memories'),
              ),
            const SettingsNote('Past chats are never changed.'),
          ],
        ),
      ),
    );
  }
}
