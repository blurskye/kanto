import 'dart:convert';

import 'package:flutter/material.dart';

import 'focus_settings_dialog.dart' show focusSettingsBackground;

import 'phone_settings_dropdown.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../rust/api.dart' as api;
import 'phone_settings_detail.dart';

typedef _ScheduleChoices = (
  String,
  Map<String, dynamic>,
  List<api.BotInfo>,
  List<api.AgentChoice>,
  List<api.ProjectChoice>,
);

class ScheduleCreatePage extends StatefulWidget {
  const ScheduleCreatePage({
    super.key,
    required this.bridge,
    required this.machineId,
  });
  final KantoBridge bridge;
  final String machineId;
  @override
  State<ScheduleCreatePage> createState() => _ScheduleCreatePageState();
}

class _ScheduleCreatePageState extends State<ScheduleCreatePage> {
  final _form = GlobalKey<FormState>();
  final _modelField = GlobalKey();
  final _dateField = GlobalKey();
  final _saveActions = GlobalKey();
  final _name = TextEditingController();
  final _prompt = TextEditingController();
  final _zone = TextEditingController(text: 'UTC');
  final _hour = TextEditingController(text: '9');
  final _minute = TextEditingController(text: '0');
  final _date = TextEditingController();
  final _tolerance = TextEditingController(text: '60');
  final _limits = List.generate(4, (_) => TextEditingController());
  final _choices = SettingsRead<_ScheduleChoices>();
  int _resource = 0;
  String? _project;
  String? _bot;
  String? _agent;
  String? _model;
  String _selection = 'direct';
  String _timing = 'daily';
  String _ambiguous = 'earlier';
  String _gap = 'skip';
  String _overlap = 'skip_while_active';
  String _missed = 'skip';
  late api.AccessOption _access = widget.bridge.accessOption(
    api.AccessChoice.workspaceWrite,
  );
  bool _paused = true;
  bool _saving = false;
  String? _error;
  bool _chooseModel = false;
  bool _skippedTime = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(ScheduleCreatePage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _resource++;
      _choices.cancel(clear: true);
      _project = _bot = _agent = _model = null;
      _saving = false;
      _error = null;
      _chooseModel = _skippedTime = false;
      _load();
    }
  }

  void _load() {
    final bridge = widget.bridge;
    final machine = widget.machineId;
    _choices.load(
      () async => (
        await bridge.newScheduleId(machine),
        jsonDecode(await bridge.poolForm(machine)) as Map<String, dynamic>,
        await bridge.listBots(machine),
        await bridge.agents(machine),
        await bridge.projects(machine),
      ),
      () => setState(() {}),
    );
  }

  void _clearErrors() {
    if (_error == null && !_chooseModel && !_skippedTime) return;
    setState(() {
      _error = null;
      _chooseModel = _skippedTime = false;
    });
  }

  void _reveal(GlobalKey key) {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final target = key.currentContext;
      if (target != null) Scrollable.ensureVisible(target);
    });
  }

  @override
  void dispose() {
    _choices.cancel();
    for (final controller in [
      _name,
      _prompt,
      _zone,
      _hour,
      _minute,
      _date,
      _tolerance,
      ..._limits,
    ]) {
      controller.dispose();
    }
    super.dispose();
  }

  Widget _select(
    String label,
    String? value,
    Map<String, String> choices,
    ValueChanged<String?> onChange, {
    bool enabled = true,
    String? errorText,
  }) => PhoneSettingsDropdown<String>(
    key: ValueKey('$label/$_selection'),
    searchable: label == 'Account and model',
    initialValue: value,
    decoration: InputDecoration(labelText: label, errorText: errorText),
    items: [
      for (final choice in choices.entries)
        DropdownMenuItem(
          value: choice.key,
          child: Text(choice.value, overflow: TextOverflow.ellipsis),
        ),
    ],
    onChanged: !enabled || _saving ? null : onChange,
  );
  Widget _number(String label, TextEditingController controller, int max) =>
      TextFormField(
        controller: controller,
        keyboardType: TextInputType.number,
        decoration: InputDecoration(labelText: label),
        validator: (value) {
          final number = int.tryParse(value ?? '');
          return number == null || number < 0 || number > max
              ? 'Enter a whole number from 0 to $max.'
              : null;
        },
      );

  Future<void> _save(String id, Map<String, dynamic> selections) async {
    if (_saving) return;
    _clearErrors();
    final valid = _form.currentState!.validate();
    if (_model == null) {
      setState(() => _chooseModel = true);
      _reveal(_modelField);
      return;
    }
    if (!valid) return;
    final bridge = widget.bridge;
    final machine = widget.machineId;
    final resource = _resource;
    bool current() => mounted && resource == _resource;
    setState(() => _saving = true);
    try {
      Map<String, dynamic> timing;
      if (_timing == 'daily') {
        timing = {
          'kind': 'daily',
          'timezone': _zone.text,
          'hour': int.parse(_hour.text),
          'minute': int.parse(_minute.text),
          'ambiguous': _ambiguous,
          'gap': _gap,
        };
      } else {
        final resolved =
            jsonDecode(
                  await bridge.resolveScheduleTime(
                    machine,
                    jsonEncode({
                      'local_datetime': _date.text,
                      'timezone': _zone.text,
                      'ambiguous': _ambiguous,
                      'gap': _gap,
                    }),
                  ),
                )
                as Map<String, dynamic>;
        if (!current()) return;
        if (resolved['at'] == null) {
          setState(() {
            _saving = false;
            _skippedTime = true;
          });
          _reveal(_dateField);
          return;
        }
        timing = {'kind': 'once', 'at': resolved['at'], 'timezone': _zone.text};
      }
      await bridge.saveSchedule(
        machine,
        jsonEncode({
          'id': id,
          'expected_revision': 0,
          'definition': {
            'name': _name.text,
            'prompt': _prompt.text,
            'project_directory_id': _project,
            'bot_id': _bot,
            'agent_id': _agent,
            'selection': selections[_model],
            'timing': timing,
            'overlap': _overlap,
            'missed': {
              'kind': _missed,
              _missed == 'skip' ? 'grace_seconds' : 'within_seconds': int.parse(
                _tolerance.text,
              ),
            },
            'access_scope': _access.value,
            'paused': _paused,
            'limits': {
              for (var index = 0; index < 4; index++)
                [
                  'model_attempts',
                  'tool_calls',
                  'parallel_workers',
                  'elapsed_seconds',
                ][index]: int.parse(
                  _limits[index].text,
                ),
            },
          },
        }),
      );
      if (current()) {
        setState(() => _saving = false);
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (current()) Navigator.of(context).pop(true);
        });
      }
    } catch (_) {
      if (current()) {
        setState(() {
          _saving = false;
          _error = "Couldn't save the schedule. Try again.";
        });
        _reveal(_saveActions);
      }
    }
  }

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: !_saving,
    child: PhoneSettingsDetail(
      surfaceColor: focusSettingsBackground(context),
      title: 'New schedule',
      children: [
        if (_choices.value case final choices?)
          Builder(
            builder: (context) {
              final (id, data, bots, agents, projects) = choices;
              final selections = <String, dynamic>{};
              final labels = <String, String>{};
              if (_selection == 'direct') {
                for (final account in data['accounts'] as List) {
                  for (final model in account['models'] as List) {
                    final key = '${account['id']}\n${model['id']}';
                    selections[key] = {
                      'kind': 'direct',
                      'provider_id': account['provider_id'],
                      'account_id': account['id'],
                      'model_id': model['id'],
                    };
                    labels[key] = '${model['label']} · ${account['label']}';
                  }
                }
              } else {
                for (final pool in data['pools'] as List? ?? []) {
                  if (pool['retired'] == true) continue;
                  for (final alias in pool['configuration']['aliases']) {
                    final key = '${pool['id']}/${alias['id']}';
                    selections[key] = {
                      'kind': 'pool',
                      'pool_id': pool['id'],
                      'alias_id': alias['id'],
                      'revision': pool['revision'],
                    };
                    labels[key] =
                        '${pool['configuration']['label']} / ${alias['label']}';
                  }
                }
              }
              final fields = <Widget>[
                OutlinedButton(
                  onPressed: _saving ? null : () => Navigator.pop(context),
                  child: const Text('Back to schedules'),
                ),
                TextFormField(
                  controller: _name,
                  decoration: const InputDecoration(labelText: 'Name'),
                ),
                TextFormField(
                  controller: _prompt,
                  minLines: 5,
                  maxLines: 12,
                  decoration: const InputDecoration(labelText: 'Prompt'),
                ),
                _select(
                  'Project',
                  _project ?? '',
                  {
                    '': 'None (use machine defaults)',
                    for (final project in projects.where(
                      (p) => p.value.startsWith('d:'),
                    ))
                      project.value.substring(2): project.label,
                  },
                  (value) =>
                      setState(() => _project = value!.isEmpty ? null : value),
                ),
                _select(
                  'Bot identity',
                  _bot ?? '',
                  {
                    '': 'None (use machine defaults)',
                    for (final bot in bots) bot.id: bot.name,
                  },
                  (value) =>
                      setState(() => _bot = value!.isEmpty ? null : value),
                ),
                _select(
                  'Agent profile',
                  _agent ?? '',
                  {
                    '': 'None (use machine defaults)',
                    for (final agent in agents.where((a) => a.isMainAgent))
                      agent.id: agent.name,
                  },
                  (value) =>
                      setState(() => _agent = value!.isEmpty ? null : value),
                ),
                _select(
                  'Model',
                  _selection,
                  {
                    'direct': 'Specific account and model',
                    'pool': 'Pool alias',
                  },
                  (value) => setState(() {
                    _selection = value!;
                    _model = null;
                  }),
                ),
                KeyedSubtree(
                  key: _modelField,
                  child: _select(
                    _selection == 'direct' ? 'Account and model' : 'Pool alias',
                    _model,
                    labels,
                    (value) => setState(() => _model = value),
                    errorText: _chooseModel ? 'Choose a model' : null,
                  ),
                ),
                _select('Timing', _timing, {
                  'daily': 'Every day',
                  'once': 'Once',
                }, (value) => setState(() => _timing = value!)),
                TextFormField(
                  controller: _zone,
                  decoration: const InputDecoration(labelText: 'Timezone'),
                ),
                if (_timing == 'daily') ...[
                  _number('Hour (0–23)', _hour, 23),
                  _number('Minute (0–59)', _minute, 59),
                ] else
                  TextFormField(
                    key: _dateField,
                    controller: _date,
                    decoration: InputDecoration(
                      labelText: 'Date and time',
                      hintText: 'YYYY-MM-DDTHH:mm',
                      errorText: _skippedTime
                          ? 'This time is skipped by daylight saving. Choose another time.'
                          : null,
                    ),
                    validator: (value) => value == null || value.isEmpty
                        ? 'Choose a date and time.'
                        : null,
                  ),
                _select(
                  'When clocks go back',
                  _ambiguous,
                  {
                    'earlier': 'Run at the first time',
                    'later': 'Run at the second time',
                  },
                  (value) => setState(() => _ambiguous = value!),
                ),
                _select(
                  'When clocks go forward',
                  _gap,
                  {
                    'skip': 'Skip that day',
                    'next_valid': 'Run at the next valid time',
                  },
                  (value) => setState(() => _gap = value!),
                ),
                _select(
                  'If the last run is still going',
                  _overlap,
                  {
                    'skip_while_active': 'Skip this run',
                    'queue_one': 'Run it after; skip any more',
                  },
                  (value) => setState(() => _overlap = value!),
                ),
                _select(
                  'If the machine was off',
                  _missed,
                  {
                    'skip': 'Skip missed runs',
                    'latest': 'Run the last missed one if it isn\'t too late',
                  },
                  (value) => setState(() => _missed = value!),
                ),
                _number(
                  'Too late after (seconds, up to 7 days)',
                  _tolerance,
                  604800,
                ),
                PhoneSettingsDropdown<api.AccessOption>(
                  initialValue: _access,
                  decoration: const InputDecoration(labelText: 'Access'),
                  items: [
                    for (final option in widget.bridge.accessOptions)
                      DropdownMenuItem(
                        value: option,
                        child: Row(
                          children: [
                            Expanded(
                              child: Text(option.title, overflow: TextOverflow.ellipsis),
                            ),
                            if (option.short != option.title)
                              Text(
                                option.short,
                                style: Theme.of(context).textTheme.bodySmall?.copyWith(
                                  color: KantoColors.of(context).textMuted,
                                ),
                              ),
                          ],
                        ),
                      ),
                  ],
                  onChanged: _saving
                      ? null
                      : (value) => setState(() => _access = value!),
                ),
                for (var index = 0; index < 4; index++)
                  _number(
                    [
                      'Model attempts',
                      'Tool operations',
                      'Parallel workers',
                      'Elapsed seconds',
                    ][index],
                    _limits[index],
                    index == 2 ? 65535 : 4294967295,
                  ),
                ListTile(
                  contentPadding: EdgeInsets.zero,
                  title: const Text('Save paused'),
                  trailing: PhoneSettingsSwitch(
                    value: _paused,
                    onChanged: _saving
                        ? null
                        : (value) {
                            _clearErrors();
                            setState(() => _paused = value);
                          },
                  ),
                ),
                Column(
                  key: _saveActions,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    if (_error != null) ...[
                      Padding(
                        padding: const EdgeInsets.only(top: 4, bottom: 8),
                        child: Text(
                          _error!,
                          style: TextStyle(
                            color: KantoColors.of(context).danger,
                            fontSize: 13,
                            height: 1.4,
                          ),
                        ),
                      ),
                      const SizedBox(height: 16),
                    ],
                    OutlinedButton(
                      onPressed: _saving ? null : () => _save(id, selections),
                      child: Text(_saving ? 'Saving…' : 'Save schedule'),
                    ),
                  ],
                ),
              ];
              return Form(
                key: _form,
                onChanged: _clearErrors,
                child: AbsorbPointer(
                  absorbing: _saving,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      for (final field in fields)
                        Padding(
                          padding: const EdgeInsets.only(bottom: 16),
                          child: field,
                        ),
                    ],
                  ),
                ),
              );
            },
          ),
      ],
    ),
  );
}
