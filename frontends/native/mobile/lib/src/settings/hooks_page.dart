import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../composer/choice_page.dart' show ComposerActionToast;
import '../icons.dart';
import 'focus_settings_dialog.dart';
import 'hook_editor_page.dart';
import 'hook_activity_page.dart';
import 'phone_settings_detail.dart';
import 'phone_settings_shell.dart'
    show PhoneSettingsRoute, phoneSettingsReducedMotion;
import 'settings_widgets.dart';

const hookTemplates = [
  ('Lint after edits', 'Check changed files', WebIcon.toolEdit(size: 16)),
  (
    'Run tests before finishing',
    'Stop if tests fail',
    Icon(Icons.check, size: 16),
  ),
  (
    'Message me when a run ends',
    'To a connected chat',
    WebIcon.paperPlane(size: 16),
  ),
];

class HooksPage extends StatefulWidget {
  const HooksPage({super.key, required this.bridge, this.machineId});
  final KantoBridge bridge;
  final String? machineId;
  @override
  State<HooksPage> createState() => _HooksPageState();
}

class _HooksPageState extends State<HooksPage> {
  late String? _machine = widget.machineId;
  List<Map<String, dynamic>>? _rows;
  String _query = '';
  bool _busy = false;
  final _toast = ComposerActionToast();
  Timer? _readRetry;
  int _readGeneration = 0;
  final _importText = <String, String>{};
  final _importRequests = <String, List<Map<String, dynamic>>>{};

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(HooksPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.machineId != widget.machineId ||
        oldWidget.bridge != widget.bridge) {
      _selectMachine(widget.machineId);
    }
  }

  @override
  void dispose() {
    _toast.clear();
    _readRetry?.cancel();
    super.dispose();
  }

  void _selectMachine(String? machine) {
    _toast.clear();
    setState(() {
      _machine = machine;
      _rows = null;
      _busy = false;
    });
    _load();
  }

  Future<void> _load() {
    _readRetry?.cancel();
    return _read(++_readGeneration, _machine, 1);
  }

  Future<void> _read(int generation, String? machine, int delay) async {
    if (machine == null) return;
    bool current() => mounted && generation == _readGeneration;
    try {
      final rows = (jsonDecode(await widget.bridge.hooksList(machine)) as List)
          .cast<Map<String, dynamic>>();
      if (!current()) return;
      final request = _importRequests[machine];
      if (request != null &&
          request.every((item) => rows.any((row) => row['id'] == item['id']))) {
        _importRequests.remove(machine);
      }
      setState(() => _rows = rows);
    } catch (_) {
      if (current()) {
        _readRetry = Timer(
          Duration(seconds: delay),
          () => _read(generation, machine, delay < 16 ? delay * 2 : 30),
        );
      }
    }
  }

  Future<void> _change(
    Future<String> Function(String machine) action, {
    required String failure,
  }) async {
    if (_busy || _machine == null) return;
    final machine = _machine!;
    final bridge = widget.bridge;
    bool current() => mounted && _machine == machine && widget.bridge == bridge;
    _toast.clear();
    setState(() => _busy = true);
    try {
      await action(machine);
    } catch (_) {
      if (mounted && current()) _toast.show(context, failure);
    } finally {
      if (current()) {
        setState(() => _busy = false);
        await _load();
      }
    }
  }

  Future<void> _edit({Map<String, dynamic>? row, int? template}) async {
    if (_machine == null || _busy) return;
    final machine = _machine!;
    final bridge = widget.bridge;
    bool current() => mounted && _machine == machine && widget.bridge == bridge;
    _toast.clear();
    setState(() => _busy = true);
    try {
      final id = row?['id'] as String? ?? await bridge.hookIdentity(machine);
      if (!mounted || _machine != machine || widget.bridge != bridge) return;
      await Navigator.of(context).push<void>(
        PhoneSettingsRoute(
          reducedMotion: phoneSettingsReducedMotion(context),
          builder: (_) => HookEditorPage(
            bridge: widget.bridge,
            machineId: machine,
            id: id,
            row: row,
            template: template,
          ),
        ),
      );
      if (current()) await _load();
    } catch (_) {
      if (mounted && current()) {
        _toast.show(context, "Couldn't open the hook. Try again.");
      }
    } finally {
      if (current()) setState(() => _busy = false);
    }
  }

  Future<void> _enable(Map<String, dynamic> row) => _change(
    (machine) async => widget.bridge.enableHook(
      machine,
      jsonEncode({
        'id': row['id'],
        'expected_revision': row['revision'],
        'mutation_id': await widget.bridge.hookIdentity(machine),
        'enabled': row['enabled'] != true,
      }),
    ),
    failure: row['enabled'] == true
        ? "Couldn't turn the hook off. Try again."
        : "Couldn't turn the hook on. Try again.",
  );

  Future<void> _move(Map<String, dynamic> row, int order) => _change(
    (machine) async => widget.bridge.saveHook(
      machine,
      jsonEncode({
        'id': row['id'],
        'expected_revision': row['revision'],
        'mutation_id': await widget.bridge.hookIdentity(machine),
        'draft': {...row['draft'] as Map, 'order': order},
      }),
    ),
    failure: "Couldn't move the hook. Try again.",
  );

  Future<void> _remove(Map<String, dynamic> row) async {
    final confirmed = await showFocusSettingsDialog<bool>(
      context,
      builder: (context) => AlertDialog(
        title: const Text('Remove hook?'),
        content: Text(
          'Remove ${row['draft']['name']}? It stops running; its history is kept.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Remove hook'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;
    await _change(
      (machine) async => widget.bridge.deleteHook(
        machine,
        jsonEncode({
          'id': row['id'],
          'expected_revision': row['revision'],
          'mutation_id': await widget.bridge.hookIdentity(machine),
          'confirmed': true,
        }),
      ),
      failure: "Couldn't delete the hook. Try again.",
    );
  }

  Future<void> _duplicate(Map<String, dynamic> row) async {
    Map<String, dynamic>? duplicate;
    await _change((machine) async {
      final id = await widget.bridge.hookIdentity(machine);
      final response = await widget.bridge.duplicateHook(
        machine,
        jsonEncode({
          'source_id': row['id'],
          'expected_revision': row['revision'],
          'new_id': id,
          'mutation_id': id,
        }),
      );
      duplicate = jsonDecode(response) as Map<String, dynamic>;
      return response;
    }, failure: "Couldn't copy the hook. Try again.");
    if (mounted && duplicate != null) await _edit(row: duplicate);
  }

  Future<void> _import() async {
    final machine = _machine;
    if (machine == null) return;
    final bridge = widget.bridge;
    final text = TextEditingController(text: _importText[machine]);
    final pending = _importRequests[machine];
    bool uncertain = pending != null;
    List<dynamic>? preview = pending?.map((item) => item['draft']).toList();
    String? error;
    bool busy = false;
    await showFocusSettingsDialog<void>(
      context,
      builder: (context) => StatefulBuilder(
        builder: (context, update) => PopScope(
          canPop: !busy,
          child: AlertDialog(
            title: const Text('Review import'),
            content: SizedBox(
              width: 360,
              child: SingleChildScrollView(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    const Text(
                      'Paste a JSON list of hooks. Imported hooks start off.',
                      style: TextStyle(fontSize: 12),
                    ),
                    const SizedBox(height: 12),
                    TextField(
                      controller: text,
                      enabled: !busy && !uncertain,
                      minLines: 5,
                      maxLines: 10,
                      style: const TextStyle(
                        fontFamily: 'Phone Mono',
                        fontSize: 12,
                      ),
                      onChanged: (_) => update(() {
                        preview = null;
                        error = null;
                      }),
                    ),
                    TextButton(
                      onPressed: busy || uncertain
                          ? null
                          : () {
                              try {
                                final value = jsonDecode(text.text);
                                if (value is! List ||
                                    value.isEmpty ||
                                    value.length > 32 ||
                                    value.any(
                                      (e) => e is! Map || e['action'] is! Map,
                                    )) {
                                  throw const FormatException();
                                }
                                update(() {
                                  preview = value;
                                  error = null;
                                });
                              } on FormatException {
                                update(() {
                                  preview = null;
                                  error = 'That JSON is not valid.';
                                });
                              }
                            },
                      child: const Text('Preview definitions'),
                    ),
                    if (preview != null)
                      for (final draft in preview!)
                        ExpansionTile(
                          title: Text(
                            [
                                  draft['name'],
                                  hookEventLabel(draft['event']),
                                  hookActionLabel(draft['action']),
                                  'disabled after import',
                                ]
                                .where(
                                  (part) => part is String && part.isNotEmpty,
                                )
                                .join(' · '),
                            style: const TextStyle(fontSize: 12),
                          ),
                          children: [
                            SelectableText(
                              const JsonEncoder.withIndent('  ').convert(draft),
                              style: const TextStyle(
                                fontFamily: 'Phone Mono',
                                fontSize: 11,
                              ),
                            ),
                          ],
                        ),
                    if (error != null || uncertain)
                      Text(
                        uncertain ? "Couldn't confirm the import." : error!,
                        style: TextStyle(color: KantoColors.of(context).danger),
                      ),
                  ],
                ),
              ),
            ),
            actions: [
              TextButton(
                onPressed: busy ? null : () => Navigator.pop(context),
                child: const Text('Back — keep import text'),
              ),
              if (preview != null)
                FilledButton(
                  onPressed: busy || uncertain
                      ? null
                      : () async {
                          update(() {
                            busy = true;
                            error = null;
                          });
                          try {
                            final requests = <Map<String, dynamic>>[];
                            for (final draft in preview!) {
                              final id = await bridge.hookIdentity(machine);
                              requests.add({
                                'id': id,
                                'expected_revision': 0,
                                'mutation_id': id,
                                'draft': draft,
                              });
                            }
                            if (!context.mounted ||
                                !mounted ||
                                _machine != machine ||
                                widget.bridge != bridge) {
                              if (context.mounted) Navigator.pop(context);
                              return;
                            }
                            _importRequests[machine] = requests;
                            await bridge.importHooks(
                              machine,
                              jsonEncode({'definitions': requests}),
                            );
                            _importRequests.remove(machine);
                            if (context.mounted) Navigator.pop(context);
                          } catch (_) {
                            if (context.mounted) {
                              update(() {
                                uncertain = _importRequests.containsKey(
                                  machine,
                                );
                                if (!uncertain) {
                                  error = "Couldn't import. Try again.";
                                }
                                busy = false;
                              });
                            }
                          }
                        },
                  child: Text(busy ? 'Importing…' : 'Import disabled hooks'),
                ),
            ],
          ),
        ),
      ),
    );
    _importText[machine] = text.text;
    text.dispose();
    if (mounted && _machine == machine) await _load();
  }

  String? _hookDetails(Map draft) {
    final text = [
      hookEventLabel(draft['event']),
      hookActionLabel(draft['action']),
    ].where((label) => label.isNotEmpty).join(' · ');
    return text.isEmpty ? null : text;
  }

  Widget _row(Map<String, dynamic> row, int index) {
    final draft = row['draft'] as Map;
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: PhoneSettingsCard(
        children: [
          PhoneSettingsTile(
            title: draft['name'] as String,
            subtitle: _hookDetails(draft),
            icon: Icons.hub_outlined,
            onTap: _busy ? null : () => _edit(row: row),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                IconButton(
                  tooltip: 'Move hook up',
                  onPressed: _busy || index == 0
                      ? null
                      : () => _move(
                          row,
                          (_rows![index - 1]['draft']['order'] as int) - 1,
                        ),
                  icon: const Icon(Icons.arrow_upward, size: 16),
                ),
                IconButton(
                  tooltip: 'Move hook down',
                  onPressed: _busy || index == _rows!.length - 1
                      ? null
                      : () => _move(
                          row,
                          (_rows![index + 1]['draft']['order'] as int) + 1,
                        ),
                  icon: const Icon(Icons.arrow_downward, size: 16),
                ),
                PhoneSettingsSwitch(
                  value: row['enabled'] == true,
                  onChanged: _busy ? null : (_) => _enable(row),
                ),
              ],
            ),
          ),
          ExpansionTile(
            expansionAnimationStyle: AnimationStyle.noAnimation,
            title: const Text('More actions', style: TextStyle(fontSize: 11)),
            children: [
              Wrap(
                spacing: 8,
                children: [
                  TextButton(
                    onPressed: _busy
                        ? null
                        : () => Navigator.of(context).push<void>(
                            PhoneSettingsRoute(
                              reducedMotion: phoneSettingsReducedMotion(
                                context,
                              ),
                              builder: (_) => HookActivityPage(
                                bridge: widget.bridge,
                                machineId: _machine!,
                                row: row,
                              ),
                            ),
                          ),
                    child: const Text('Activity & test'),
                  ),
                  TextButton(
                    onPressed: _busy ? null : () => _duplicate(row),
                    child: const Text('Duplicate disabled'),
                  ),
                  TextButton(
                    onPressed: _busy ? null : () => _remove(row),
                    child: const Text('Remove…'),
                  ),
                ],
              ),
            ],
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final colors = KantoColors.of(context);
    final enabled = !_busy && _machine != null;
    return PhoneSettingsDetail(
      title: 'Hooks',
      surfaceColor: focusSettingsBackground(context),
      onRefresh: _load,
      machinePicker: PhoneSettingsMachinePicker(
        referenceStyle: true,
        bridge: widget.bridge,
        value: _machine,
        onChanged: _busy ? null : _selectMachine,
      ),
      children: [
        TextField(
          onChanged: (value) => setState(() => _query = value),
          style: const TextStyle(fontSize: 13),
          decoration: InputDecoration(
            hintStyle: TextStyle(color: colors.textMuted),
            hintText: 'Search hooks',
            constraints: const BoxConstraints.tightFor(height: 39),
            contentPadding: const EdgeInsets.symmetric(
              horizontal: 10,
              vertical: 8,
            ),
          ),
        ),
        const SizedBox(height: 8),
        Row(
          children: [
            OutlinedButton(
              style: OutlinedButton.styleFrom(
                padding: const EdgeInsets.symmetric(horizontal: 10),
              ),
              onPressed: enabled ? _import : null,
              child: const Text('Import'),
            ),
            const SizedBox(width: 8),
            FilledButton(
              style: FilledButton.styleFrom(
                padding: const EdgeInsets.symmetric(horizontal: 10),
                side: BorderSide(color: colors.border),
              ),
              onPressed: enabled ? _edit : null,
              child: const Text('+ New hook'),
            ),
          ],
        ),
        const SizedBox(height: 20),
        if (_machine == null)
          const SettingsNote('No machine is chosen.')
        else if (_rows?.isEmpty == true)
          const PhoneSettingsCard(
            children: [
              SizedBox(
                height: 76,
                child: Center(
                  child: Text(
                    'No hooks yet',
                    style: TextStyle(fontSize: 13, color: Color(0xff989898)),
                  ),
                ),
              ),
            ],
          )
        else if (_rows != null)
          for (var i = 0; i < _rows!.length; i++)
            if ('${_rows![i]['draft']['name']} ${hookEventLabel(_rows![i]['draft']['event'] as String)} ${hookActionLabel(_rows![i]['draft']['action'] as Map)}'
                .toLowerCase()
                .contains(_query.toLowerCase()))
              _row(_rows![i], i),
        const SizedBox(height: 26),
        Padding(
          padding: const EdgeInsets.only(left: 9, bottom: 12),
          child: Text(
            'Add from a template',
            style: TextStyle(fontSize: 11, color: colors.textMuted),
          ),
        ),
        for (var i = 0; i < hookTemplates.length; i++)
          Padding(
            padding: const EdgeInsets.only(bottom: 10),
            child: PhoneSettingsCard(
              children: [
                InkWell(
                  onTap: enabled ? () => _edit(template: i) : null,
                  child: SizedBox(
                    height: 90,
                    child: Padding(
                      padding: const EdgeInsets.all(12),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: [
                          hookTemplates[i].$3,
                          Text(
                            hookTemplates[i].$1,
                            style: const TextStyle(
                              fontSize: 13,
                              fontWeight: FontWeight.w400,
                            ),
                          ),
                          Text(
                            hookTemplates[i].$2,
                            style: TextStyle(
                              fontSize: 11,
                              color: colors.textMuted,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
      ],
    );
  }
}
