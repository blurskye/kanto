import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';

import '../phone_motion.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import 'focus_settings_dialog.dart';
import 'phone_settings_detail.dart';
import 'settings_widgets.dart';

const hookEvents = {
  'before_run': 'Before run',
  'before_tool': 'Before tool',
  'after_tool': 'After tool',
  'after_file_edit': 'After file edit',
  'before_success': 'Before finishing',
  'finished': 'Run finished',
  'failed': 'Run failed',
};
String hookEventLabel(Object? event) => hookEvents[event] ?? '';
String hookActionLabel(Map action) => switch (action['kind']) {
  'command' => 'Command',
  'check' => 'Check',
  'managed_formatter' => 'Format files',
  'connector_notification' => 'Send a message',
  _ => '',
};

Map<String, dynamic> newHookDraft(int? template) => {
  'schema_version': 1,
  'name': switch (template) {
    0 => 'Lint after edits',
    1 => 'Run tests before finishing',
    2 => 'Message me when a run ends',
    _ => 'New hook',
  },
  'event': switch (template) {
    0 => 'after_file_edit',
    1 => 'before_success',
    2 => 'finished',
    _ => 'before_run',
  },
  'scope': {'kind': 'machine'},
  'filter': {
    'tool_kinds': <String>[],
    'file_globs': <String>[],
    'outcomes': <String>[],
  },
  'action': switch (template) {
    0 => {
      'kind': 'command',
      'command': {
        'executable': 'bun',
        'arguments': ['run', 'lint'],
        'directory_id': '',
        'cwd': '.',
        'secrets': [],
      },
    },
    1 => {
      'kind': 'check',
      'check': {
        'kind': 'command',
        'command': {
          'executable': 'bun',
          'arguments': ['test'],
          'directory_id': '',
          'cwd': '.',
          'secrets': [],
        },
      },
    },
    2 => {
      'kind': 'connector_notification',
      'bot_id': '',
      'destination': {
        'source_id': '',
        'conversation_id': '',
        'thread_id': null,
        'direct': false,
      },
    },
    _ => {
      'kind': 'check',
      'check': {'kind': 'file_exists', 'directory_id': '', 'path': ''},
    },
  },
  'timeout_seconds': template == 1 ? 300 : 30,
  'failure_policy': template == 0 || template == 2 ? 'warn' : 'required',
  'order': 0,
};

class HookEditorPage extends StatefulWidget {
  const HookEditorPage({
    super.key,
    required this.bridge,
    required this.machineId,
    required this.id,
    this.row,
    this.template,
  });
  final KantoBridge bridge;
  final String machineId;
  final String id;
  final Map<String, dynamic>? row;
  final int? template;
  @override
  State<HookEditorPage> createState() => _HookEditorPageState();
}

class _HookEditorPageState extends State<HookEditorPage> {
  late Map<String, dynamic> _baseline =
      widget.row?['draft'] as Map<String, dynamic>? ??
      newHookDraft(widget.template);
  late int _revision = widget.row?['revision'] as int? ?? 0;
  final _fields = <String, TextEditingController>{};
  String _event = 'before_run';
  String _scope = 'machine';
  String _action = 'exists';
  bool _required = true;
  bool _busy = false;
  bool _leaving = false;
  bool _uncertain = false;
  bool _checkFields = false;
  Map<String, String> _projects = const {};
  Map<String, String> _bots = const {};
  Timer? _choiceRetry;

  Future<void> _loadChoices([int delay = 1]) async {
    final bridge = widget.bridge;
    final machine = widget.machineId;
    final id = widget.id;
    try {
      final (projects, bots) = await (
        bridge.botProjects(machine),
        bridge.listBots(machine),
      ).wait;
      if (mounted &&
          widget.bridge == bridge &&
          widget.machineId == machine &&
          widget.id == id) {
        setState(() {
          _projects = {
            for (final project in projects) project.value: project.label,
          };
          _bots = {for (final bot in bots) bot.id: bot.name};
        });
      }
    } catch (_) {
      if (mounted &&
          widget.bridge == bridge &&
          widget.machineId == machine &&
          widget.id == id) {
        _choiceRetry = Timer(
          Duration(seconds: delay),
          () => _loadChoices(delay < 16 ? delay * 2 : 30),
        );
      }
    }
  }

  bool get _gate =>
      ['before_run', 'before_tool', 'before_success'].contains(_event);
  String _text(String name) => _fields[name]!.text;

  @override
  void initState() {
    super.initState();
    _reset();
    _loadChoices();
  }

  @override
  void dispose() {
    _choiceRetry?.cancel();
    for (final field in _fields.values) {
      field.dispose();
    }
    super.dispose();
  }

  void _reset() {
    final draft = _baseline;
    _event = draft['event'] as String;
    final scope = draft['scope'] as Map;
    _scope = scope['kind'] as String;
    final action = draft['action'] as Map;
    final check = action['check'] as Map?;
    _action = switch (action['kind']) {
      'command' => 'command',
      'managed_formatter' => 'formatter',
      'connector_notification' => 'notify',
      'check' => switch (check?['kind']) {
        'command' => 'check',
        'file_revision_unchanged' => 'revision',
        'file_exists' => 'exists',
        _ => '',
      },
      _ => '',
    };
    final command =
        action['command'] as Map? ?? check?['command'] as Map? ?? {};
    _required = draft['failure_policy'] == 'required';
    final values = <String, String>{
      'Name': draft['name'] as String,
      'scopeProject': scope['directory_id'] as String? ?? '',
      'scopeBot': scope['bot_id'] as String? ?? '',
      'Project':
          (command['directory_id'] ?? check?['directory_id'] ?? '') as String,
      'Project-relative file path': (check?['path'] ?? '') as String,
      'Program': (command['executable'] ?? '') as String,
      'Folder': (command['cwd'] ?? '.') as String,
      'Arguments': jsonEncode(command['arguments'] ?? []),
      'Secrets': jsonEncode(command['secrets'] ?? []),
      'Bot': (action['bot_id'] ?? '') as String,
      'Send to': jsonEncode(action['destination'] ?? {}),
      'Tools': jsonEncode(draft['filter']['tool_kinds']),
      'File patterns in the project (JSON array)': jsonEncode(
        draft['filter']['file_globs'],
      ),
      'Run result': jsonEncode(draft['filter']['outcomes']),
      'Timeout in seconds (1–30, checks up to 300)': draft['timeout_seconds']
          .toString(),
      'Order': draft['order'].toString(),
    };
    for (final entry in values.entries) {
      if (_fields.containsKey(entry.key)) {
        _fields[entry.key]!.text = entry.value;
      } else {
        _fields[entry.key] = TextEditingController(text: entry.value);
      }
    }
    _checkFields = false;
  }

  String get _scopeField => _scope == 'project' ? 'scopeProject' : 'scopeBot';

  Map<String, dynamic> _draft() {
    final command = {
      'executable': _text('Program'),
      'arguments': jsonDecode(_text('Arguments')),
      'directory_id': _text('Project'),
      'cwd': _text('Folder'),
      'secrets': jsonDecode(_text('Secrets')),
    };
    return {
      'schema_version': 1,
      'name': _text('Name'),
      'event': _event,
      'scope': {
        'kind': _scope,
        if (_scope != 'machine')
          (_scope == 'project' ? 'directory_id' : 'bot_id'): _text(_scopeField),
      },
      'filter': {
        'tool_kinds': jsonDecode(_text('Tools')),
        'file_globs': jsonDecode(
          _text('File patterns in the project (JSON array)'),
        ),
        'outcomes': jsonDecode(_text('Run result')),
      },
      'action': switch (_action) {
        'command' => {'kind': 'command', 'command': command},
        'check' => {
          'kind': 'check',
          'check': {'kind': 'command', 'command': command},
        },
        'formatter' => {'kind': 'managed_formatter', 'command': command},
        'revision' => {
          'kind': 'check',
          'check': {'kind': 'file_revision_unchanged'},
        },
        'notify' => {
          'kind': 'connector_notification',
          'bot_id': _text('Bot'),
          'destination': jsonDecode(_text('Send to')),
        },
        'exists' => {
          'kind': 'check',
          'check': {
            'kind': 'file_exists',
            'directory_id': _text('Project'),
            'path': _text('Project-relative file path'),
          },
        },
        _ => _baseline['action'],
      },
      'timeout_seconds': int.parse(
        _text('Timeout in seconds (1–30, checks up to 300)'),
      ),
      'failure_policy': _gate && _required ? 'required' : 'warn',
      'order': int.parse(_text('Order')),
    };
  }

  bool get _dirty {
    try {
      return _revision == 0 || jsonEncode(_draft()) != jsonEncode(_baseline);
    } catch (_) {
      return true;
    }
  }

  Future<void> _back() async {
    if (_busy || _leaving) return;
    final discard =
        !_dirty ||
        await showFocusSettingsDialog<bool>(
              context,
              builder: (context) => AlertDialog(
                title: const Text('Discard hook edits?'),
                content: const Text('Discard your changes to this hook?'),
                actions: [
                  TextButton(
                    onPressed: () => Navigator.pop(context, false),
                    child: const Text('Cancel'),
                  ),
                  FilledButton(
                    onPressed: () => Navigator.pop(context, true),
                    child: const Text('Discard and return'),
                  ),
                ],
              ),
            ) ==
            true;
    if (discard && mounted) {
      setState(() => _leaving = true);
      Navigator.pop(context);
    }
  }

  void _clearFeedback() {
    _checkFields = false;
    ScaffoldMessenger.of(context).hideCurrentSnackBar();
  }

  void _saveRejected() {
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(content: Text("Couldn't save the hook. Try again.")),
    );
  }

  Map<String, dynamic>? _checkedDraft() {
    _clearFeedback();
    try {
      return _draft();
    } on FormatException {
      setState(() => _checkFields = true);
      return null;
    }
  }

  Future<void> _save() async {
    final draft = _checkedDraft();
    if (draft == null) return;
    setState(() => _busy = true);
    try {
      final mutation = await widget.bridge.hookIdentity(widget.machineId);
      if (!mounted) return;
      // The bridge doesn't distinguish a rejection from a lost reply.
      _uncertain = true;
      final row =
          jsonDecode(
                await widget.bridge.saveHook(
                  widget.machineId,
                  jsonEncode({
                    'id': widget.id,
                    'expected_revision': _revision,
                    'mutation_id': mutation,
                    'draft': draft,
                  }),
                ),
              )
              as Map<String, dynamic>;
      if (mounted) {
        setState(() {
          _revision = row['revision'] as int;
          _baseline = row['draft'] as Map<String, dynamic>;
          _uncertain = false;
        });
      }
    } catch (_) {
      if (mounted && !_uncertain) _saveRejected();
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _compare() async {
    if (_checkedDraft() == null) return;
    setState(() => _busy = true);
    try {
      final rows =
          jsonDecode(await widget.bridge.hooksList(widget.machineId)) as List;
      if (!mounted) return;
      final matches = rows.where((r) => r['id'] == widget.id);
      if (matches.isEmpty) {
        setState(() => _uncertain = false);
        _saveRejected();
        return;
      }
      final row = matches.first as Map<String, dynamic>;
      final accept = await showPhoneSheet<bool>(
        context: context,
        builder: (sheet) => SafeArea(
          top: false,
          child: SizedBox(
            width: double.infinity,
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    'Changed on the machine',
                    style: Theme.of(sheet).textTheme.titleMedium,
                  ),
                  const SizedBox(height: 8),
                  const Text('Keep yours or load theirs?'),
                  const SizedBox(height: 16),
                  Align(
                    alignment: Alignment.centerRight,
                    child: Wrap(
                      spacing: 8,
                      children: [
                        OutlinedButton(
                          onPressed: () => Navigator.pop(sheet, false),
                          child: const Text('Load theirs'),
                        ),
                        FilledButton(
                          onPressed: () => Navigator.pop(sheet, true),
                          child: const Text('Keep yours'),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
      if (accept != null && mounted) {
        setState(() {
          _revision = row['revision'] as int;
          _baseline = row['draft'] as Map<String, dynamic>;
          _uncertain = false;
          if (!accept) _reset();
        });
      }
    } catch (_) {
      if (mounted) _saveRejected();
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Widget _field(String label, {bool json = false}) => Padding(
    padding: const EdgeInsets.only(bottom: 12),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(label, style: const TextStyle(fontSize: 13)),
        const SizedBox(height: 4),
        TextField(
          key: ValueKey(label),
          controller: _fields[label],
          enabled: !_busy,
          minLines: json ? 3 : 1,
          maxLines: json ? 6 : 1,
          onChanged: (_) => setState(_clearFeedback),
          style: TextStyle(
            fontSize: 13,
            fontFamily: json ? 'Phone Mono' : 'Phone Sans',
          ),
        ),
      ],
    ),
  );

  Widget _select(
    String label,
    String value,
    Map<String, String> choices,
    ValueChanged<String> onChanged, {
    String? field,
  }) => Padding(
    padding: const EdgeInsets.only(bottom: 12),
    child: DropdownButtonFormField<String>(
      key: ValueKey((field ?? label, value, choices.containsKey(value))),
      initialValue: choices.containsKey(value) ? value : null,
      isExpanded: true,
      decoration: InputDecoration(
        labelText: label,
        floatingLabelBehavior: FloatingLabelBehavior.always,
      ),
      style: TextStyle(
        fontSize: 13,
        fontFamily: 'Phone Sans',
        color: KantoColors.of(context).textPrimary,
      ),
      items: choices.entries
          .map((e) => DropdownMenuItem(value: e.key, child: Text(e.value)))
          .toList(),
      onChanged: _busy || choices.isEmpty
          ? null
          : (next) {
              if (next != null) {
                setState(() {
                  _clearFeedback();
                  onChanged(next);
                });
              }
            },
    ),
  );

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: _leaving,
    onPopInvokedWithResult: (didPop, result) {
      if (!didPop) _back();
    },
    child: PhoneSettingsDetail(
      title: 'Hooks',
      surfaceColor: focusSettingsBackground(context),
      children: [
        Row(
          children: [
            TextButton(
              onPressed: _busy ? null : _back,
              child: const Text('Back'),
            ),
            const Text('Edit hook', style: TextStyle(fontSize: 18)),
          ],
        ),
        const SizedBox(height: 12),
        _field('Name'),
        _select('When', _event, hookEvents, (value) {
          _event = value;
          if (!_gate) _required = false;
        }),
        _select('Where', _scope, const {
          'machine': 'This machine',
          'project': 'One project',
          'bot': 'One bot',
        }, (value) => _scope = value),
        if (_scope == 'project' || _scope == 'bot')
          _select(
            _scope == 'project' ? 'Project' : 'Bot',
            _text(_scopeField),
            _scope == 'project' ? _projects : _bots,
            (value) => _fields[_scopeField]!.text = value,
            field: _scopeField,
          ),
        _select('Do', _action, const {
          'exists': 'Check: project file exists',
          'revision': 'Check: file on disk is unchanged',
          'command': 'Run a program',
          'check': 'Run checks',
          'formatter': 'Format files',
          'notify': 'Send a message',
        }, (value) => _action = value),
        if (['exists', 'command', 'check', 'formatter'].contains(_action))
          _select(
            'Project',
            _text('Project'),
            _projects,
            (value) => _fields['Project']!.text = value,
          ),
        if (_action == 'exists') _field('Project-relative file path'),
        if (['command', 'check', 'formatter'].contains(_action)) ...[
          _field('Program'),
          _field('Folder'),
          _field('Arguments', json: true),
          _field('Secrets', json: true),
          const Text(
            "Commands aren't sandboxed. They run with the machine's permissions.",
            style: TextStyle(fontSize: 12),
          ),
        ],
        if (_action == 'notify')
          _select(
            'Bot',
            _text('Bot'),
            _bots,
            (value) => _fields['Bot']!.text = value,
          ),
        if (_action == 'formatter')
          const Text(
            'Formats the file after an agent edit. Skips it if it changed again; your unsaved edits are not replaced.',
            style: TextStyle(fontSize: 12),
          ),
        ExpansionTile(
          title: const Text('More settings', style: TextStyle(fontSize: 12)),
          children: [
            if (_action == 'notify') _field('Send to', json: true),
            _field('Tools', json: true),
            _field('File patterns in the project (JSON array)', json: true),
            _field('Run result', json: true),
            _field('Timeout in seconds (1–30, checks up to 300)'),
            _field('Order'),
            CheckboxListTile(
              value: _required,
              onChanged: _busy || !_gate
                  ? null
                  : (value) => setState(() {
                      _clearFeedback();
                      _required = value!;
                    }),
              title: const Text(
                'Required check — stops the action if it fails',
                style: TextStyle(fontSize: 12),
              ),
            ),
            const Text(
              'Hooks that run after an action can only warn.',
              style: TextStyle(fontSize: 12),
            ),
          ],
        ),
        if (_checkFields)
          const SettingsNote('Check the fields and try again.', isError: true),
        Wrap(
          alignment: WrapAlignment.end,
          spacing: 8,
          children: [
            TextButton(
              onPressed: _busy
                  ? null
                  : () => setState(() {
                      _clearFeedback();
                      _reset();
                    }),
              child: const Text('Discard changes'),
            ),
            FilledButton(
              onPressed: _busy || !_dirty || _uncertain ? null : _save,
              child: Text(_busy ? 'Saving…' : 'Save hook'),
            ),
          ],
        ),
        if (_uncertain && !_busy)
          const SettingsNote("Couldn't confirm the save."),
        if (_revision > 0 || _uncertain)
          TextButton(
            onPressed: _busy ? null : _compare,
            child: const Text('Read and compare saved hook'),
          ),
      ],
    ),
  );
}
