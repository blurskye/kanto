import 'dart:async';

import 'package:flutter/material.dart';

import '../bridge.dart';
import '../color_tokens.dart';
import '../rust/api.dart' as api;
import '../phone_motion.dart';
import 'focus_settings_dialog.dart' show focusSettingsBackground;
import 'model_overrides_page.dart';
import 'provider_tools_section.dart';
import 'phone_preferences.dart';
import 'settings_icon.dart';
import 'phone_settings_detail.dart';
import 'settings_widgets.dart';

class ToolsPermissionsPage extends StatefulWidget {
  const ToolsPermissionsPage({
    super.key,
    required this.bridge,
    required this.machineId,
  });

  final KantoBridge bridge;
  final String? machineId;

  @override
  State<ToolsPermissionsPage> createState() => _ToolsPermissionsPageState();
}

class _ToolsPermissionsPageState extends State<ToolsPermissionsPage> {
  late String? _machineId = widget.machineId;
  final _page = SettingsRead<List<api.ToolRuleRow>>();
  final _internet = SettingsRead<bool>();
  final _choices = SettingsRead<List<api.ToolRuleChoice>>();
  String? _selectedTool;
  StreamSubscription<api.MachineUpdate>? _updates;
  bool? _internetDraft;
  (String, bool)? _switchDraft;
  int _resource = 0;
  bool _saving = false;
  bool _awaitingRules = false;

  @override
  void initState() {
    super.initState();
    _watch();
    _refresh();
  }

  @override
  void didUpdateWidget(ToolsPermissionsPage oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _select(widget.machineId);
    }
  }

  @override
  void dispose() {
    _updates?.cancel();
    _page.cancel();
    _internet.cancel();
    _choices.cancel();
    super.dispose();
  }

  void _select(String? machineId) {
    _resource++;
    _page.cancel(clear: true);
    _internet.cancel(clear: true);
    _choices.cancel(clear: true);
    setState(() {
      _machineId = machineId;
      _selectedTool = null;
      _saving = false;
      _awaitingRules = false;
      _internetDraft = null;
      _switchDraft = null;
    });
    _watch();
    _refresh();
  }

  void _watch() {
    _updates?.cancel();
    final machineId = _machineId;
    if (machineId == null) return;
    _updates = widget.bridge.watchMachine(machineId).listen((update) {
      if (update
          case api.MachineUpdate_DataChanged(
            machineId: final changed,
            :final domain,
          )
          when changed == machineId &&
              (domain == api.PhoneChangeDomain.toolPolicy ||
                  domain == api.PhoneChangeDomain.extensions ||
                  domain == api.PhoneChangeDomain.all)) {
        unawaited(_refresh());
      }
    }, onError: (Object _) {});
  }

  Future<void> _refresh() async {
    final machineId = _machineId;
    if (machineId == null || _saving) return;
    final bridge = widget.bridge;
    await Future.wait([
      _page.load(
        () => bridge.toolRules(machineId),
        () => setState(() => _awaitingRules = false),
      ),
      _internet.load(() => bridge.internet(machineId), () => setState(() {})),
      _choices.load(
        () => bridge.toolRuleChoices(machineId),
        () => setState(() {}),
      ),
    ]);
  }

  void _saveFailure() {
    if (ModalRoute.of(context)?.isCurrent == false) return;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(
        const SnackBar(content: Text(PhoneSettingsFeedback.saveFailure)),
      );
  }

  Future<void> _setInternet(bool enabled) async {
    final machineId = _machineId;
    if (_saving || machineId == null) return;
    final resource = _resource;
    var saved = false;
    setState(() {
      _saving = true;
      _internetDraft = enabled;
    });
    try {
      await widget.bridge.setInternet(machineId, enabled);
      saved = true;
    } catch (_) {
      // Restore the last value below.
    }
    if (!mounted || resource != _resource) return;
    setState(() {
      _saving = false;
      if (saved) _internet.value = enabled;
      _internetDraft = null;
    });
    if (!saved) _saveFailure();
    unawaited(_refresh());
  }

  // Null means the page moved on while the sheet or write was open.
  Future<bool?> _change(
    int resource,
    api.ToolRuleRow rule, {
    bool? enabled,
    bool? granted,
    api.PhoneRule? choice,
  }) async {
    final machineId = _machineId;
    if (!mounted ||
        resource != _resource ||
        machineId == null ||
        _saving ||
        _awaitingRules) {
      return null;
    }
    final next = api.ToolRuleRow(
      tool: rule.tool,
      enabled: enabled ?? rule.enabled,
      granted: granted ?? rule.granted,
      rule: choice ?? rule.rule,
    );
    setState(() {
      _saving = true;
      if (enabled != null) _switchDraft = (rule.tool, enabled);
    });
    try {
      await widget.bridge.updateToolRule(
        machineId: machineId,
        tool: rule.tool,
        enabled: next.enabled,
        granted: next.granted,
        choice: next.rule,
      );
    } catch (_) {
      if (!mounted || resource != _resource) return null;
      setState(() {
        _saving = false;
        _switchDraft = null;
      });
      return false;
    }
    if (!mounted || resource != _resource) return null;
    setState(() {
      _saving = false;
      _switchDraft = null;
      final rows = _page.value ?? const <api.ToolRuleRow>[];
      _page.value = [
        for (final row in rows)
          if (row.tool == next.tool) next else row,
        if (!rows.any((row) => row.tool == next.tool)) next,
      ];
      _awaitingRules = true;
    });
    _refresh();
    return true;
  }

  Future<void> _edit(api.ToolRuleRow rule, String name) async {
    final resource = _resource;
    final saved = await showPhoneSheet<bool>(
      context: context,
      backgroundColor: KantoColors.of(context).panel,
      builder: (context) => _ToolRuleSheet(
        rule: rule,
        name: name,
        onSave: (granted, choice) => _change(
          resource,
          rule,
          granted: granted,
          choice: choice,
          // Allowing a previously disabled tool also turns it back on.
          enabled: choice != rule.rule && choice == api.PhoneRule.allow
              ? true
              : null,
        ),
      ),
    );
    if (mounted &&
        resource == _resource &&
        saved == true &&
        _selectedTool == rule.tool) {
      setState(() => _selectedTool = null);
    }
  }

  @override
  Widget build(BuildContext context) => PhoneSettingsDetail(
    title: 'Tools & permissions',
    surfaceColor: focusSettingsBackground(context),
    onRefresh: _refresh,
    machinePicker: PhoneSettingsMachinePicker(
      bridge: widget.bridge,
      value: _machineId,
      referenceStyle: true,
      onChanged: _saving ? null : _select,
    ),
    children: [
      if (_machineId == null)
        const SettingsNote('No machine is chosen.')
      else ...[
        if (_internet.value case final internet?)
          PhoneSettingsSection(
            title: 'Internet',
            bottomSpacing: 10,
            child: PhoneSettingsCard(
              children: [
                PhoneSettingsTile(
                  title: 'Internet access',
                  subtitle: 'Off blocks downloads and installs.',
                  icon: Icons.language,
                  trailing: MergeSemantics(
                    child: Semantics(
                      label: 'Internet access',
                      child: PhoneSettingsSwitch(
                        value: _internetDraft ?? internet,
                        onChanged: _saving ? null : _setInternet,
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ProviderToolsSection(
          key: ValueKey(_resource),
          bridge: widget.bridge,
          machineId: _machineId!,
        ),
        if (_page.value case final rules?)
          Builder(
            builder: (context) {
              final builtins = rules.where(
                (rule) =>
                    !rule.tool.startsWith('mcp:') &&
                    !rule.tool.startsWith('extension:') &&
                    !rule.tool.contains('workflow'),
              );
              final extra = rules.where(
                (rule) =>
                    rule.tool.startsWith('mcp:') ||
                    rule.tool.startsWith('extension:'),
              );
              final choices = {
                for (final choice
                    in _choices.value ?? const <api.ToolRuleChoice>[])
                  choice.tool: choice.label,
              };
              final addable = Map.of(choices)
                ..removeWhere(
                  (tool, _) => extra.any((rule) => rule.tool == tool),
                );
              final selected = addable.containsKey(_selectedTool)
                  ? _selectedTool
                  : null;
              final canChange = !_saving && !_awaitingRules;
              return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  if (builtins.isNotEmpty)
                    PhoneSettingsSection(
                      title: 'Built-in',
                      child: PhoneSettingsCard(
                        children: [for (final rule in builtins) _tile(rule)],
                      ),
                    ),
                  PhoneSettingsSection(
                    title: 'Tool rules',
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        if (addable.isNotEmpty) ...[
                          Row(
                            children: [
                              Expanded(
                                child: DropdownButtonFormField<String>(
                                  key: ValueKey(selected),
                                  initialValue: selected,
                                  hint: const Text('Choose a tool'),
                                  decoration: const InputDecoration(),
                                  isExpanded: true,
                                  items: [
                                    for (final entry in addable.entries)
                                      DropdownMenuItem(
                                        value: entry.key,
                                        child: Text(
                                          entry.value,
                                          overflow: TextOverflow.ellipsis,
                                        ),
                                      ),
                                  ],
                                  onChanged: canChange
                                      ? (value) => setState(
                                          () => _selectedTool = value,
                                        )
                                      : null,
                                ),
                              ),
                              const SizedBox(width: 8),
                              OutlinedButton.icon(
                                icon: const Icon(Icons.add, size: 14),
                                label: const Text('Add rule'),
                                onPressed: !canChange || selected == null
                                    ? null
                                    : () => _edit(
                                        api.ToolRuleRow(
                                          tool: selected,
                                          enabled: true,
                                          granted: true,
                                          rule: api.PhoneRule.allow,
                                        ),
                                        addable[selected]!,
                                      ),
                              ),
                            ],
                          ),
                          const SizedBox(height: 8),
                        ],
                        PhoneSettingsCard(
                          children: [
                            if (extra.isEmpty)
                              const PhoneSettingsEmpty('No rules'),
                            for (final rule in extra)
                              _tile(
                                rule,
                                label:
                                    choices[rule.tool] ??
                                    _externalName(rule.tool),
                              ),
                          ],
                        ),
                      ],
                    ),
                  ),
                  Theme(
                    data: Theme.of(context).copyWith(
                      hoverColor: KantoColors.of(context).hover,
                      focusColor: KantoColors.of(context).hover,
                      highlightColor: KantoColors.of(context).hover,
                      splashFactory: NoSplash.splashFactory,
                    ),
                    child: PhoneSettingsCard(
                      children: [
                        PhoneSettingsTile(
                          title: 'Codemode per model',
                          subtitle: 'Codemode and guidance',
                          iconWidget: const SettingsIcon('Model overrides'),
                          onTap: () => Navigator.of(context).push<void>(
                            phonePanelRoute(
                              context,
                              builder: (_) => ModelOverridesPage(
                                bridge: widget.bridge,
                                machineId: _machineId,
                              ),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
              );
            },
          ),
      ],
    ],
  );

  String _externalName(String tool) {
    final name = tool.split(':').last.replaceAll(RegExp(r'[_-]+'), ' ').trim();
    return name.isEmpty ? 'Tool' : name[0].toUpperCase() + name.substring(1);
  }

  Widget _tile(api.ToolRuleRow rule, {String? label}) {
    final tool = _tools[rule.tool];
    final name = label ?? tool?.$1 ?? rule.tool;
    final canChange = !_saving && !_awaitingRules;
    final draft = _switchDraft;
    return PhoneSettingsTile(
      title: name,
      subtitle: tool?.$2,
      icon: label == null
          ? (tool?.$3 ?? Icons.memory_outlined)
          : Icons.power_outlined,
      onTap: canChange ? () => _edit(rule, name) : null,
      trailing: MergeSemantics(
        child: Semantics(
          label: 'Allow $name',
          child: PhoneSettingsSwitch(
            value: draft?.$1 == rule.tool
                ? draft!.$2
                : rule.enabled && rule.rule == api.PhoneRule.allow,
            onChanged: !canChange
                ? null
                : (value) async {
                    final saved = await _change(
                      _resource,
                      rule,
                      enabled: value,
                      choice: value ? api.PhoneRule.allow : api.PhoneRule.block,
                    );
                    if (saved == false) _saveFailure();
                  },
          ),
        ),
      ),
    );
  }
}

const _tools = <String, (String, String, IconData)>{
  'exec_command': (
    'Run commands',
    'Shell commands on this machine',
    Icons.terminal,
  ),
  'apply_patch': (
    'Edit files',
    'Create, change and delete files',
    Icons.edit_outlined,
  ),
  'command_run': (
    'Run commands',
    'Shell commands on this machine',
    Icons.terminal,
  ),
  'file_patch': (
    'Edit files',
    'Create, change and delete files',
    Icons.edit_outlined,
  ),
  'web_fetch': ('Read web pages', 'Fetch and read web pages', Icons.search),
  'web_search': ('Web search', 'Search and read web pages', Icons.search),
  'subagent_start': (
    'Subagents',
    'Hand separate work to another agent',
    Icons.people_outline,
  ),
  'todo_write': ('Todo list', 'Track steps for longer work', Icons.done_all),
  'browser': (
    'Browser',
    'Loads the browser skill to open and use pages',
    Icons.language,
  ),
  'subagent': (
    'Subagents',
    'Hand separate work to another agent',
    Icons.people_outline,
  ),
  'todo': ('Todo list', 'Track steps for longer work', Icons.done_all),
};

class _ToolRuleSheet extends StatefulWidget {
  const _ToolRuleSheet({
    required this.rule,
    required this.name,
    required this.onSave,
  });

  final api.ToolRuleRow rule;
  final String name;
  final Future<bool?> Function(bool, api.PhoneRule) onSave;

  @override
  State<_ToolRuleSheet> createState() => _ToolRuleSheetState();
}

class _ToolRuleSheetState extends State<_ToolRuleSheet> {
  late bool _granted = widget.rule.granted;
  late api.PhoneRule _choice = widget.rule.rule;
  bool _saving = false;
  bool _showSaveFailure = false;
  Timer? _failureTimer;

  @override
  void dispose() {
    _failureTimer?.cancel();
    super.dispose();
  }

  void _clearFailure() {
    _failureTimer?.cancel();
    _showSaveFailure = false;
  }

  Future<void> _save() async {
    setState(() {
      _clearFailure();
      _saving = true;
    });
    final saved = await widget.onSave(_granted, _choice);
    if (!mounted) return;
    setState(() {
      _saving = false;
      _showSaveFailure = saved == false;
    });
    if (_showSaveFailure) {
      _failureTimer = Timer(const Duration(seconds: 4), () {
        setState(() => _showSaveFailure = false);
      });
    } else {
      // Rebuild PopScope before closing the sheet.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) Navigator.of(context).pop(saved);
      });
    }
  }

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: !_saving,
    child: SafeArea(
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Expanded(
                  child: Text(
                    widget.name,
                    style: const TextStyle(
                      fontSize: 15,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
                IconButton(
                  tooltip: 'Close',
                  onPressed: _saving ? null : () => Navigator.of(context).pop(),
                  icon: const Icon(Icons.close, size: 18),
                ),
              ],
            ),
            PhoneSettingsCard(
              children: [
                PhoneSettingsTile(
                  title: 'Granted',
                  trailing: PhoneSettingsSwitch(
                    value: _granted,
                    onChanged: _saving
                        ? null
                        : (value) => setState(() {
                            _clearFailure();
                            _granted = value;
                          }),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 16),
            const Text('Rule'),
            const SizedBox(height: 6),
            DropdownButtonFormField<api.PhoneRule>(
              initialValue: _choice,
              decoration: const InputDecoration(border: OutlineInputBorder()),
              items: const [
                DropdownMenuItem(
                  value: api.PhoneRule.allow,
                  child: Text('Allow'),
                ),
                DropdownMenuItem(
                  value: api.PhoneRule.block,
                  child: Text('Block'),
                ),
              ],
              onChanged: _saving
                  ? null
                  : (value) {
                      if (value == null) return;
                      setState(() {
                        _clearFailure();
                        _choice = value;
                      });
                    },
            ),
            const SizedBox(height: 16),
            Row(
              children: [
                Expanded(
                  child: !_showSaveFailure
                      ? const SizedBox.shrink()
                      : Align(
                          alignment: Alignment.centerLeft,
                          child: Semantics(
                            liveRegion: true,
                            child: Container(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 17,
                                vertical: 11,
                              ),
                              decoration: BoxDecoration(
                                color: KantoColors.of(context).raised,
                                border: Border.all(
                                  color: KantoColors.of(context).border,
                                ),
                                borderRadius: BorderRadius.circular(10),
                              ),
                              child: const Text(
                                PhoneSettingsFeedback.saveFailure,
                                style: TextStyle(fontSize: 11),
                              ),
                            ),
                          ),
                        ),
                ),
                const SizedBox(width: 12),
                FilledButton(
                  onPressed: _saving ? null : _save,
                  child: const Text('Done'),
                ),
              ],
            ),
          ],
        ),
      ),
    ),
  );
}
