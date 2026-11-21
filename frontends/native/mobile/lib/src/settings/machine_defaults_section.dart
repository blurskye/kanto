import 'dart:convert';

import 'package:flutter/material.dart';

import '../bridge.dart';
import '../rust/api.dart' as api;
import 'phone_settings_detail.dart';
import 'phone_preferences.dart';

class MachineDefaultsSection extends StatefulWidget {
  const MachineDefaultsSection({
    super.key,
    required this.bridge,
    required this.machineId,
  });
  final KantoBridge bridge;
  final String machineId;
  @override
  State<MachineDefaultsSection> createState() => _MachineDefaultsSectionState();
}

class _MachineDefaultsSectionState extends State<MachineDefaultsSection> {
  final _agents = SettingsRead<List<api.AgentChoice>>();
  final _models = SettingsRead<List<api.ProviderModels>>();
  final _defaults = SettingsRead<Map<String, dynamic>>();
  final _feedback = PhoneSettingsFeedback();
  Map<String, dynamic>? _draft;
  bool _saving = false;
  bool _awaitingDefaults = false;
  int _resource = 0;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(MachineDefaultsSection oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.bridge != widget.bridge ||
        oldWidget.machineId != widget.machineId) {
      _resource++;
      _agents.cancel(clear: true);
      _models.cancel(clear: true);
      _defaults.cancel(clear: true);
      _draft = null;
      _saving = false;
      _awaitingDefaults = false;
      _load();
    }
  }

  @override
  void dispose() {
    _agents.cancel();
    _models.cancel();
    _defaults.cancel();
    super.dispose();
  }

  void _load() {
    final bridge = widget.bridge;
    final id = widget.machineId;
    _agents.load(() => bridge.agents(id), () => setState(() {}));
    _models.load(() => bridge.modelMenu(id), () => setState(() {}));
    _loadDefaults();
  }

  void _loadDefaults() {
    final bridge = widget.bridge;
    final id = widget.machineId;
    _defaults.load(
      () async {
        final source = await bridge.machineDefaults(id);
        return jsonDecode(source) as Map<String, dynamic>;
      },
      () => setState(() {
        if (_awaitingDefaults) _draft = null;
        _awaitingDefaults = false;
      }),
    );
  }

  Future<void> _save(Map<String, dynamic> selection) async {
    final view = _defaults.value;
    if (view == null || _saving || _awaitingDefaults) return;
    final resource = _resource;
    final finish = _feedback.begin(context);
    setState(() {
      _saving = true;
      _draft = selection;
    });
    try {
      await widget.bridge.saveMachineDefaults(
        widget.machineId,
        jsonEncode({'revision': view['revision'], 'selection': selection}),
      );
      if (!mounted || resource != _resource) return;
      setState(() => _awaitingDefaults = true);
    } catch (_) {
      if (!mounted || resource != _resource) return;
      finish(PhoneSettingsFeedback.saveFailure);
    } finally {
      if (mounted && resource == _resource) setState(() => _saving = false);
    }
    _loadDefaults();
  }

  @override
  Widget build(BuildContext context) {
    final view = _defaults.value;
    if (view == null) return const SizedBox(height: 44);
    final agents = _agents.value ?? const <api.AgentChoice>[];
    final providers = _models.value ?? const <api.ProviderModels>[];
    final canSave = !_saving && !_awaitingDefaults;
    final selection =
        _draft ??
        Map<String, dynamic>.from(
          view['selection'] as Map? ??
              {
                'agent_id': '',
                'provider_id': '',
                'model_id': '',
                'thinking_variant': 'Default',
                'model_selection': null,
              },
        );
    final agent = selection['agent_id'] as String;
    final model = '${selection['provider_id']}\n${selection['model_id']}';
    final thinking = selection['thinking_variant'] as String;
    final mainAgents = agents.where((a) => a.isMainAgent).toList();
    final modelOptions = <String, String>{
      for (final provider in providers)
        for (final item in provider.models)
          '${provider.providerId}\n${item.id}': item.label,
    };
    final efforts = <String, String>{};
    for (final provider in providers.where(
      (p) => p.providerId == selection['provider_id'],
    )) {
      for (final item in provider.models.where(
        (m) => m.id == selection['model_id'],
      )) {
        for (final effort in item.efforts) {
          efforts[effort.label] = effort.label;
        }
      }
    }
    final agentOptions = {for (final a in mainAgents) a.id: a.name};
    final hasSavedModel = (selection['model_id'] as String).isNotEmpty;
    void change(String key, String value) {
      if (_draft == null && selection[key] == value) return;
      _save({...selection, key: value});
    }

    return PhoneSettingsSection(
      title: 'New chats start with',
      child: PhoneSettingsCard(
        children: [
          _select(
            'Agent',
            Icons.smart_toy_outlined,
            agent,
            agentOptions,
            agent.isEmpty ? 'Not set' : agent,
            canSave ? (value) => change('agent_id', value) : null,
          ),
          _select(
            'Model',
            Icons.psychology_outlined,
            model,
            modelOptions,
            hasSavedModel ? 'Saved model' : 'Not set',
            canSave
                ? (value) {
                    if (value == model) {
                      if (_draft != null) _save(selection);
                      return;
                    }
                    final parts = value.split('\n');
                    _save({
                      ...selection,
                      'provider_id': parts[0],
                      'model_id': parts[1],
                      'model_selection': null,
                    });
                  }
                : null,
          ),
          _select(
            'Thinking',
            Icons.monitor_heart_outlined,
            thinking,
            efforts,
            thinking.isEmpty ? 'Default' : thinking,
            canSave ? (value) => change('thinking_variant', value) : null,
          ),
        ],
      ),
    );
  }

  Widget _select(
    String label,
    IconData icon,
    String value,
    Map<String, String> options,
    String savedLabel,
    ValueChanged<String>? onChanged,
  ) => Padding(
    padding: const EdgeInsets.fromLTRB(11, 9, 11, 9),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        PhoneSettingsTile(title: label, icon: icon),
        const SizedBox(height: 4),
        DropdownButtonFormField<String>(
          key: ValueKey('$label/$value'),
          initialValue: value,
          isExpanded: true,
          items: [
            for (final option in options.entries)
              DropdownMenuItem(value: option.key, child: Text(option.value)),
            if (!options.containsKey(value))
              DropdownMenuItem(
                value: value,
                enabled: false,
                child: Text(savedLabel),
              ),
          ],
          onChanged: options.isEmpty || onChanged == null
              ? null
              : (next) => onChanged(next!),
        ),
      ],
    ),
  );
}
