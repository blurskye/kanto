import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:flutter/material.dart';

import 'phone_settings_dropdown.dart';

import '../bridge.dart';
import '../composer/choice_page.dart' show ComposerActionToast;
import '../icons.dart';
import '../phone_motion.dart';
import '../color_tokens.dart';
import 'settings_icon.dart';
import 'focus_settings_dialog.dart';
import 'phone_settings_detail.dart';
import 'settings_form_dialog.dart';
import 'settings_widgets.dart';

const _maxBackupBytes = 8 * 1024 * 1024;

class BackupImportPage extends StatefulWidget {
  const BackupImportPage({
    super.key,
    required this.bridge,
    required this.machineId,
  });

  final KantoBridge bridge;
  final String? machineId;

  @override
  State<BackupImportPage> createState() => _BackupImportPageState();
}

class _BackupImportPageState extends State<BackupImportPage> {
  late String? _machineId = widget.machineId;
  String _scope = 'agents';
  String? _bot;
  final _bots = ValueNotifier<List<dynamic>>([]);
  final _toast = ComposerActionToast();
  Timer? _botRetry;
  int _botRead = 0;
  bool _busy = false;
  String? _status;

  @override
  void initState() {
    super.initState();
    _loadBots();
  }

  @override
  void didUpdateWidget(covariant BackupImportPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.machineId != widget.machineId ||
        oldWidget.bridge != widget.bridge) {
      _selectMachine(widget.machineId);
    }
  }

  @override
  void dispose() {
    _botRetry?.cancel();
    _bots.dispose();
    _toast.clear();
    super.dispose();
  }

  void _selectMachine(String? machine) {
    _toast.clear();
    _botRead++;
    setState(() {
      _machineId = machine;
      _bot = null;
      _bots.value = [];
      _busy = false;
      _status = null;
    });
    _loadBots();
  }

  void _loadBots() {
    _botRetry?.cancel();
    final request = ++_botRead;
    final machine = _machineId;
    if (machine != null) unawaited(_readBots(machine, request, 1));
  }

  Future<void> _readBots(String machine, int request, int delay) async {
    bool current() => mounted && request == _botRead;
    try {
      final bots =
          jsonDecode(await widget.bridge.backupBots(machine)) as List<dynamic>;
      if (current()) setState(() => _bots.value = bots);
    } catch (_) {
      if (current()) {
        _botRetry = Timer(Duration(seconds: delay), () {
          unawaited(_readBots(machine, request, delay < 16 ? delay * 2 : 30));
        });
      }
    }
  }

  Future<void> _export() async {
    if (_busy) return;
    _toast.clear();
    final request = _botRead;
    bool current() => mounted && request == _botRead;
    setState(() {
      _busy = true;
      _status = null;
    });
    try {
      final text = _scope == 'shortcuts'
          ? jsonEncode(
              (jsonDecode(await widget.bridge.shortcutSettings())
                  as Map<String, dynamic>)['overrides'],
            )
          : await widget.bridge.exportBackup(
              _machineId!,
              jsonEncode({
                'scope': _scope == 'agents'
                    ? 'agent_profiles'
                    : {
                        'bot_transcripts': {'bot_id': _bot},
                      },
              }),
            );
      if (!current()) return;
      final bytes = Uint8List.fromList(utf8.encode(text));
      if (bytes.length > _maxBackupBytes) {
        throw StateError('The export is over 8 MiB. Choose less to export.');
      }
      final path = await FilePicker.saveFile(
        dialogTitle: 'Export',
        fileName:
            'kanto-${_scope == 'agents'
                ? 'agents'
                : _scope == 'shortcuts'
                ? 'shortcuts'
                : 'chats'}.json',
        bytes: bytes,
      );
      if (current() && path != null) {
        setState(() => _status = 'Export downloaded.');
      }
    } catch (_) {
      if (mounted && request == _botRead) {
        _toast.show(context, "Couldn't create the export.");
      }
    } finally {
      if (current()) setState(() => _busy = false);
    }
  }

  Future<void> _import() async {
    _toast.clear();
    final request = _botRead;
    final bridge = widget.bridge;
    final machine = _machineId!;
    final imported = await showPhoneSheet<bool>(
      context: context,
      builder: (_) => _ImportSheet(
        bridge: bridge,
        machineId: machine,
        bots: _bots,
        isCurrent: () => mounted && request == _botRead,
      ),
    );
    if (mounted && request == _botRead && imported == true) {
      setState(() => _status = 'Import finished.');
    }
  }

  Widget _exportPicker({
    Key? key,
    required String title,
    required Widget icon,
    String? value,
    String? placeholder,
    required List<DropdownMenuItem<String>> items,
    required ValueChanged<String?> onChanged,
  }) => Column(
    children: [
      PhoneSettingsTile(
        title: title,
        referenceStyle: true,
        padding: const EdgeInsets.symmetric(horizontal: 12),
        iconWidget: icon,
      ),
      Padding(
        padding: const EdgeInsets.fromLTRB(12, 0, 12, 10),
        child: PhoneSettingsDropdown<String>(
          key: key,
          title: title,
          initialValue: value,
          hint: placeholder == null ? null : Text(placeholder),
          decoration: const InputDecoration(
            constraints: BoxConstraints.tightFor(height: 44),
            contentPadding: EdgeInsets.symmetric(horizontal: 14, vertical: 12),
          ),
          items: items,
          onChanged: _busy
              ? null
              : (value) {
                  _toast.clear();
                  onChanged(value);
                },
        ),
      ),
    ],
  );

  @override
  Widget build(BuildContext context) => PhoneSettingsDetail(
    title: 'Import & export',
    referenceStyle: true,
    surfaceColor: focusSettingsBackground(context),
    machinePicker: PhoneSettingsMachinePicker(
      bridge: widget.bridge,
      value: _machineId,
      referenceStyle: true,
      fontSize: 13,
      onChanged: _busy ? null : _selectMachine,
    ),
    children: [
      if (_machineId == null)
        const SettingsNote('No machine is chosen.')
      else ...[
        PhoneSettingsSection(
          title: 'Export',
          referenceStyle: true,
          bottomSpacing: 22,
          child: PhoneSettingsCard(
            children: [
              _exportPicker(
                title: 'What to export',
                icon: const SettingsIcon('Import & export'),
                value: _scope,
                items: const [
                  DropdownMenuItem(
                    value: 'agents',
                    child: Text('Agent profiles'),
                  ),
                  DropdownMenuItem(value: 'chats', child: Text('Bot chats')),
                  DropdownMenuItem(
                    value: 'shortcuts',
                    child: Text('Keyboard shortcuts'),
                  ),
                ],
                onChanged: (value) => setState(() => _scope = value!),
              ),
              if (_scope == 'chats')
                _exportPicker(
                  key: ValueKey(_machineId),
                  title: 'Bot',
                  icon: const WebIcon.agent(size: 16),
                  value: _bot,
                  placeholder: 'Choose a bot',
                  items: [
                    for (final bot in _bots.value)
                      DropdownMenuItem(
                        value: bot['id'] as String,
                        child: Text(bot['name'] as String),
                      ),
                  ],
                  onChanged: (value) => setState(() => _bot = value),
                ),
              PhoneSettingsTile(
                title: 'Download export',
                referenceStyle: true,
                subtitle: 'Leaves out sign-ins, secrets and drafts',
                trailing: FilledButton(
                  onPressed: _busy || (_scope == 'chats' && _bot == null)
                      ? null
                      : _export,
                  child: Text(_busy ? 'Exporting…' : 'Export'),
                ),
              ),
            ],
          ),
        ),
        PhoneSettingsSection(
          title: 'Import',
          referenceStyle: true,
          bottomSpacing: 0,
          child: PhoneSettingsCard(
            children: [
              PhoneSettingsTile(
                title: 'Import an export',
                referenceStyle: true,
                subtitle: 'Agent profiles, bot chats or keyboard shortcuts',
                iconWidget: const WebIcon.fileCode(size: 16),
                trailing: OutlinedButton(
                  onPressed: _busy ? null : _import,
                  child: const Text('Import'),
                ),
              ),
            ],
          ),
        ),
        if (_status != null) SettingsNote(_status!),
        Text(
          "This isn't a full restore. Providers, other settings and attachments aren't included.",
          style: TextStyle(
            fontSize: 12,
            height: 1.4,
            color: KantoColors.of(context).textMuted,
          ),
        ),
      ],
    ],
  );
}

class _ImportSheet extends StatefulWidget {
  const _ImportSheet({
    required this.bridge,
    required this.machineId,
    required this.bots,
    required this.isCurrent,
  });

  final KantoBridge bridge;
  final String machineId;
  final ValueListenable<List<dynamic>> bots;
  final bool Function() isCurrent;

  @override
  State<_ImportSheet> createState() => _ImportSheetState();
}

class _ImportSheetState extends State<_ImportSheet> {
  String? _filename;
  Map<String, dynamic>? _backup;
  Map<String, dynamic>? _preview;
  final _decisions = <int, String>{};

  List<Map<String, dynamic>> get _collisions =>
      (_preview?['collisions'] as List<dynamic>? ?? const [])
          .cast<Map<String, dynamic>>();

  bool get _ready =>
      _preview?['can_apply'] == true &&
      _collisions.every((item) => _decisions.containsKey(item['key']['position']));
  Map<String, dynamic>? _shortcutBaseline;
  bool get _shortcuts =>
      _backup != null && !_backup!.containsKey('format_version');
  String? _bot;
  String? _error;
  bool _busy = false;
  bool _unknown = false;
  bool _sent = false;

  bool get _chats =>
      _backup?['data'] is Map &&
      (_backup!['data'] as Map).containsKey('transcripts');

  Future<void> _choose() async {
    var failure = "Couldn't read the file.";
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final picked = await FilePicker.pickFiles();
      if (!mounted || picked.isEmpty) return;
      final file = picked.single;
      final length = await file.length();
      if (length == null) throw const FormatException();
      if (length > _maxBackupBytes) {
        failure = 'Choose a file smaller than 8 MiB.';
        throw const FormatException();
      }
      final bytes = await file.readAsBytes();
      if (bytes.length > _maxBackupBytes) {
        failure = 'Choose a file smaller than 8 MiB.';
        throw const FormatException();
      }
      failure = _reviewFailure;
      final backup = jsonDecode(utf8.decode(bytes));
      if (backup is! Map<String, dynamic>) throw const FormatException();
      if (!mounted) return;
      setState(() {
        _backup = backup;
        _filename = file.name;
        _preview = null;
        _shortcutBaseline = null;
      });
    } catch (_) {
      if (mounted) setState(() => _error = failure);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  static const _reviewFailure = "That file isn't a Kanto export.";

  Future<void> _review() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      if (_shortcuts) {
        final page =
            jsonDecode(await widget.bridge.shortcutSettings())
                as Map<String, dynamic>;
        final rows = (page['rows'] as List<dynamic>)
            .cast<Map<String, dynamic>>();
        for (final entry in _backup!.entries) {
          if (!rows.any(
                (row) => row['id'] == entry.key && row['editable'] == true,
              ) ||
              entry.value is! List) {
            throw const FormatException();
          }
        }
        if (mounted) {
          setState(() {
            _shortcutBaseline = Map<String, dynamic>.from(
              page['overrides'] as Map,
            );
            _preview = {
              'can_apply': true,
              'items': _backup!.length,
              'messages': 0,
            };
          });
        }
        return;
      }
      final preview =
          jsonDecode(
                await widget.bridge.previewBackupImport(
                  widget.machineId,
                  jsonEncode({
                    'backup': _backup,
                    'destination_bot_id': _chats ? _bot : null,
                  }),
                ),
              )
              as Map<String, dynamic>;
      if (mounted) {
        setState(() {
          _decisions.clear();
          _preview = preview;
        });
      }
    } catch (_) {
      if (mounted) setState(() => _error = _reviewFailure);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _apply() async {
    final preview = _preview!;
    _sent = false;
    if (!widget.isCurrent()) throw const FormatException();
    setState(() => _error = null);
    if (_shortcuts) {
      final current =
          jsonDecode(await widget.bridge.shortcutSettings())
              as Map<String, dynamic>;
      if (!mounted ||
          !widget.isCurrent() ||
          jsonEncode(current['overrides']) != jsonEncode(_shortcutBaseline)) {
        throw const FormatException();
      }
      _sent = true;
      await widget.bridge.saveShortcutSettings(jsonEncode(_backup));
      return;
    }
    final collisions = _collisions.toList()
      ..sort((a, b) => (a['key']['position'] as int).compareTo(b['key']['position'] as int));
    final decisions = [
      for (final collision in collisions)
        {'key': collision['key'], 'choice': _decisions[collision['key']['position']]},
    ];
    _sent = true;
    final result =
        jsonDecode(
              await widget.bridge.applyBackupImport(
                widget.machineId,
                jsonEncode({
                  'preview_id': preview['id'],
                  'expected_revision': preview['revision'],
                  'decisions': decisions,
                  'observe_only': _unknown,
                }),
              ),
            )
            as Map<String, dynamic>;
    final echoed = result['decisions'] as List<dynamic>;
    if (echoed.length != decisions.length ||
        !List.generate(decisions.length, (i) {
          final expected = decisions[i];
          final actual = echoed[i] as Map<String, dynamic>;
          final key = expected['key'] as Map<String, dynamic>;
          return actual['choice'] == expected['choice'] &&
              key.entries.every((entry) => actual['key'][entry.key] == entry.value);
        }).every((matches) => matches) ||
        result['expected_revision'] != preview['revision'] ||
        result['preview_id'] != preview['id'] ||
        result['outcome'] != 'applied' ||
        result['verified'] != true) {
      throw const FormatException();
    }
  }

  void _importFailed() {
    if (!widget.isCurrent()) return;
    setState(() {
      if (_sent) {
        _unknown = true;
      } else {
        _preview = null;
        _error = _reviewFailure;
      }
    });
  }

  @override
  Widget build(BuildContext context) => SettingsFormDialog(
    title: _filename == null ? 'Import file' : 'Import $_filename',
    controllers: const [],
    saveLabel: _unknown && !_shortcuts ? 'See what was imported' : 'Import',
    onSave: !_busy && _ready && (!_unknown || !_shortcuts) ? _apply : null,
    onFailure: _importFailed,
    fields: [
      OutlinedButton(
        onPressed: _busy || _unknown ? null : _choose,
        child: Text(_filename ?? 'Choose file'),
      ),
      if (_chats)
        ValueListenableBuilder<List<dynamic>>(
          valueListenable: widget.bots,
          builder: (context, bots, _) => PhoneSettingsDropdown<String>(
            initialValue: _bot,
            decoration: const InputDecoration(
              labelText: 'Add chats to',
              hintText: 'Choose a bot',
            ),
            items: [
              for (final bot in widget.isCurrent() ? bots : <dynamic>[])
                DropdownMenuItem(
                  value: bot['id'] as String,
                  child: Text(bot['name'] as String),
                ),
            ],
            onChanged: _busy || _unknown || !widget.isCurrent()
                ? null
                : (value) => setState(() {
                    _bot = value;
                    _preview = null;
                    _error = null;
                  }),
          ),
        ),
      if (_preview == null)
        FilledButton(
          onPressed:
              _busy || _unknown || _backup == null || (_chats && _bot == null)
              ? null
              : _review,
          child: Text(_busy ? 'Working…' : 'Preview'),
        ),
      if (_preview != null) ...[
        PhoneSettingsCard(
          children: [
            PhoneSettingsTile(
              title:
                  '${_preview!['items']} items · ${_preview!['messages']} messages',
              icon: Icons.check,
            ),
            for (final item in _collisions)
              PhoneSettingsDropdown<String>(
                key: ValueKey('import-${_preview!['id']}-${item['key']['position']}'),
                initialValue: _decisions[item['key']['position']],
                decoration: InputDecoration(labelText: item['name'] as String),
                hint: const Text('Choose'),
                items: [
                  const DropdownMenuItem(value: 'skip', child: Text('Skip')),
                  DropdownMenuItem(
                    value: 'keep_both',
                    child: Text('Keep both · ${item['copy_name']}', overflow: TextOverflow.ellipsis),
                  ),
                ],
                onChanged: _busy || _unknown
                    ? null
                    : (choice) {
                        if (choice != null) {
                          setState(() => _decisions[item['key']['position'] as int] = choice);
                        }
                      },
              ),
          ],
        ),
      ],
      if (_unknown)
        const SettingsNote("Couldn't confirm the import.", isError: true),
      if (_error != null) SettingsNote(_error!, isError: true),
      if (_preview?['can_apply'] != true || _unknown)
        OutlinedButton(
          onPressed: _busy ? null : () => Navigator.of(context).pop(),
          child: const Text('Cancel'),
        ),
    ],
  );
}
